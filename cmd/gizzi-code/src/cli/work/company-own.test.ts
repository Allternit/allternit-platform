import { describe, expect, test } from "bun:test"
import * as company from "./company"
import * as own from "./company-own"
import cases from "./own-teams.cases.json"

const [bake, cakes] = cases.teams as any[]
const record = {
  name: "Corner Bakery",
  made: true,
  joined: [],
  rules: {},
  crew: {},
  seats: [],
  setup: { biz: "bakery", off: [], later: 1 },
  futureField: { keep: ["me", 1, null, true] },
}
const bot = (id: string, name: string, more: Partial<company.Bot> = {}): company.Bot => ({ id, name, aka: [], config: {}, systemPrompt: "", description: "", owns: [], ...more })
const calendar = bot("agent-calendar", "Calendar helper", { systemPrompt: "Mind the calendar." })

/** An account with one company row and its bots. `bots` and `row` can be changed to stand in for another device. */
function account(start: Record<string, any>, bots: company.Bot[] = [calendar]) {
  const row = { id: "r1", metadata: { officeCompany: "personal", officeRev: "a", officeData: company.pack(start) } as any }
  const log: string[] = []
  const backups: any[] = []
  const state = { bots, failing: new Set<string>(), onCreate: undefined as (() => void) | undefined, backupFails: false, away: false }
  let kept: company.Kept | undefined
  const deps = {
    org: "personal",
    who: "baker@example.com",
    account: {
      list: async () => {
        if (state.away) throw new company.AccountError("offline")
        return [structuredClone(row)]
      },
      patch: async (_: string, body: any) => {
        log.push("save")
        row.metadata = body.metadata
      },
    },
    cache: { read: async () => kept && structuredClone(kept), write: async (k: company.Kept) => void (kept = structuredClone(k)), readTried: async () => undefined, writeTried: async () => {} },
    backup: async (copy: any) => {
      if (state.backupFails) throw new Error("disk full")
      log.push("backup")
      backups.push(copy)
      return "/backups/1.json"
    },
    bots: {
      list: async () => state.bots,
      create: async (body: any) => {
        if (state.failing.has(body.bot_profile.displayName)) throw new Error("No room.")
        const id = `made-${state.bots.length}`
        log.push(`create ${body.bot_profile.displayName}`)
        state.bots = [...state.bots, bot(id, body.bot_profile.displayName, { config: body.config, systemPrompt: body.system_prompt, description: body.description, owns: body.owns })]
        state.onCreate?.()
        return id
      },
      update: async (id: string, body: any) => {
        log.push(`update ${id}`)
        state.bots = state.bots.map((b) => (b.id === id ? { ...b, systemPrompt: body.system_prompt ?? b.systemPrompt, owns: body.owns ?? b.owns, config: { ...b.config, ...body.config } } : b))
      },
    },
    now: () => Date.UTC(2026, 11, 30),
    say: () => {},
  } as unknown as company.Deps
  const saved = () => company.unpack(row.metadata.officeData)
  return { deps, row, log, backups, state, saved }
}

describe("changing own teams", () => {
  test("only the changed team is written; everything else in the record stays, known or not", async () => {
    const { deps, saved } = account({ ...record, own: [{ ...bake, later: "x" }, { ...cakes, later: { a: 1 } }] })
    expect((await own.editBot(deps, "morning bake", "otto", { job: "Counts the flour", ask: [""] })).ok).toBe(true)
    const now = saved()
    expect(now.futureField).toEqual(record.futureField)
    expect(now.setup.later).toBe(1)
    expect(now.own[1]).toEqual({ ...cakes, later: { a: 1 } })
    expect(now.own[0]).toMatchObject({ later: "x", bots: [bake.bots[0], { id: "b-0tt0bb", job: "Counts the flour" }] })
    expect(now.own[0].bots[1].ask).toBeUndefined()
    expect(now.joined).toEqual([])
  })

  test("a change made on another device meanwhile is not overwritten", async () => {
    const { deps, row, saved } = account({ ...record, own: [bake] })
    const list = deps.account.list
    let reads = 0
    deps.account.list = async () => {
      if (++reads === 2) row.metadata = { ...row.metadata, officeRev: "b", officeData: company.pack({ ...record, own: [{ ...bake, name: "Night bake" }] }) }
      return list()
    }
    const out = await own.editTeam(deps, bake.id, { goal: "More bread" })
    expect(out.ok).toBe(false)
    expect(out.json.error).toContain("another device")
    expect(saved().own[0]).toMatchObject({ name: "Night bake", goal: bake.goal })
  })

  test("text over a limit is refused, not cut", async () => {
    const { deps, log } = account({ ...record, own: [bake] })
    expect((await own.editBot(deps, bake.id, "Otto", { job: "x".repeat(241) })).json.error).toContain("240")
    expect(log).toEqual([])
  })

  test("a team that makes the company too big is refused in the contract's words", async () => {
    // Random text does not pack, so this record is just under the limit.
    const noise = Buffer.from(crypto.getRandomValues(new Uint8Array(45_000))).toString("base64")
    const { deps, log } = account({ ...record, own: [], docs: [{ n: "a", b: noise }] })
    const job = () => Buffer.from(crypto.getRandomValues(new Uint8Array(150))).toString("base64").slice(0, 200)
    const out = await own.addTeam(deps, { name: "Big", bots: Array.from({ length: 12 }, (_, i) => `Bot ${i}: ${job()}`) })
    expect(out.json.error).toStartWith("Your company would be bigger than your account can keep.")
    expect(log).toEqual([])
  })

  test("a bot only on this device, or one with a place already, can't take a place", async () => {
    const { deps, log } = account({ ...record, own: [bake, cakes] }, [calendar, bot("local-agent-1", "Pocket")])
    expect((await own.editBot(deps, bake.id, "Otto", { use: "Pocket" })).json.error).toContain("only on this device")
    expect((await own.editBot(deps, bake.id, "Otto", { use: "Calendar helper" })).json.error).toContain("Cake orders")
    expect(log).toEqual([])
  })

  test("removing a team asks first, then takes out everything the company kept about it", async () => {
    const start = { ...record, own: [bake, cakes], crew: { [bake.id]: { "b-0tt0bb": "agent-otto" } }, rules: { [bake.id]: ["Wash hands"] }, setup: { ...record.setup, off: [`${bake.id}/b-0tt0bb`, "finance"], same: { [`${bake.id}/b-0tt0bb`]: "new" } } }
    const { deps, log, saved } = account(start)
    const asked = await own.removeTeam(deps, bake.id)
    expect(asked.lines.join(" ")).toContain("in your account")
    expect(log).toEqual([])
    expect((await own.removeTeam(deps, bake.id, asked.next)).ok).toBe(true)
    expect(saved()).toMatchObject({ own: [cakes], crew: {}, rules: {}, setup: { off: ["finance"], same: {}, later: 1 } })
  })
})

describe("what bots are told", () => {
  test("a change reaches the bot made for the place, never a bot of yours that took one", async () => {
    const crew = { [cakes.id]: { "b-r0s4cc": "rosa", "b-p1p0dd": "agent-calendar" } }
    const rosa = bot("rosa", "Rosa", { config: { officeTeam: cakes.id, officeRole: "b-r0s4cc", officeName: "Rosa" }, systemPrompt: "Be kind." })
    const { deps, log, state } = account({ ...record, own: [cakes], crew }, [calendar, rosa])
    expect((await own.editTeam(deps, cakes.id, { line: "Cakes to order" })).ok).toBe(true)
    expect((await company.addRule(deps, cakes.id, "Never promise a time")).ok).toBe(true)
    expect(log.filter((l) => l.startsWith("update"))).toEqual(["update rosa", "update rosa"])
    expect(state.bots.find((b) => b.id === "rosa")!.systemPrompt).toMatch(/^Be kind\.[\s\S]*Cakes to order[\s\S]*Never promise a time/)
    // Only this command writes to it, and only the Office part.
    expect((await own.addJob(deps, cakes.id, "Pippo")).ok).toBe(true)
    expect(state.bots.find((b) => b.id === "agent-calendar")).toMatchObject({ owns: ["Pick-up times"], config: {} })
    expect(state.bots.find((b) => b.id === "agent-calendar")!.systemPrompt).toStartWith("Mind the calendar.\n\nOFFICE JOB:")
  })
})

describe("import", () => {
  test("only shows what would happen until --apply, then keeps the old record before it saves", async () => {
    const { deps, log, backups, saved } = account({ ...record, own: [] }, [calendar, bot("agent-otto", "otto")])
    const dry = await own.importTeams(deps, { teams: [bake, cakes] })
    expect(dry.json).toMatchObject({ dryRun: true, account: "baker@example.com", org: "personal", counts: { all: 4, fresh: 2, reused: 1, open: 1 } })
    expect(dry.lines.join("\n")).toContain("baker@example.com")
    expect(log).toEqual([])
    expect((await own.importTeams(deps, { teams: [bake, cakes] }, { apply: true })).ok).toBe(true)
    // No bot is made, also not in a company that is made already.
    expect(log).toEqual(["backup", "save"])
    expect(backups[0]).toMatchObject({ rev: "a", company: { ...record, own: [] } })
    expect(saved().own).toEqual([bake, cakes])
    // And back again.
    expect((await own.restore(deps, backups[0], "yes")).ok).toBe(true)
    expect(saved()).toEqual({ ...record, own: [] })
  })

  test("saves nothing when the old record can't be kept, or the account can't be reached", async () => {
    const { deps, log, state } = account({ ...record, own: [] })
    state.backupFails = true
    expect((await own.importTeams(deps, [bake], { apply: true })).ok).toBe(false)
    state.backupFails = false
    await company.load(deps)
    state.away = true
    expect((await own.importTeams(deps, [bake], { apply: true })).json.error).toContain("could not be reached")
    expect(log).toEqual([])
  })

  test("a team you have is found by name, keeps its ids and is only replaced when you say so", async () => {
    const { deps, saved, log } = account({ ...record, own: [{ ...bake, later: 1 }] })
    const file = [{ name: "MORNING BAKE", lead: "Mila", bots: [{ n: "Otto", job: "Counts the flour" }, { n: "Mila", job: "Plans" }] }]
    expect((await own.importTeams(deps, file)).json.found[0].is).toBe("clash")
    expect((await own.importTeams(deps, file, { apply: true })).ok).toBe(false)
    expect(log).toEqual([])
    expect((await own.importTeams(deps, file, { apply: true, replace: true })).ok).toBe(true)
    expect(saved().own).toMatchObject([{ id: bake.id, later: 1, name: "MORNING BAKE", lead: "b-m1l4aa", bots: [{ id: "b-0tt0bb", job: "Counts the flour" }, { id: "b-m1l4aa" }] }])
  })

  test("one bad team stops the whole file", async () => {
    const { deps, log } = account({ ...record, own: [] })
    const out = await own.importTeams(deps, [cakes, { name: "Shop", bots: [{ n: "Rosa", job: "Sells" }] }], { apply: true })
    expect(out.json.error).toContain("Cake orders already has a bot with this name")
    expect(log).toEqual([])
  })
})

describe("making the bots", () => {
  const start = { ...record, own: [bake, cakes], setup: { ...record.setup, same: { [`${bake.id}/b-0tt0bb`]: "new" } }, seats: [{ id: "s1", holder: { kind: "bot", name: "Mila" } }] }

  test("a name you already have has to be answered first", async () => {
    const { deps, log } = account({ ...start, setup: record.setup }, [calendar, bot("agent-otto", "otto")])
    const out = await own.create(deps, bake.id, "anything")
    expect(out).toMatchObject({ ok: false, json: { counts: { open: 1 } } })
    expect(out.next).toBeUndefined()
    expect(log).toEqual([])
  })

  test("nothing is made without the code of exactly this list", async () => {
    const { deps, log, state } = account(start)
    const asked = await own.create(deps, bake.id)
    expect(asked.lines.join("\n")).toMatch(/2 bots\. 2 new[\s\S]*Mila, leads\. New[\s\S]*Otto\. New/)
    expect(log).toEqual([])
    // Someone made an Otto in the meantime, so the list that was confirmed is not the list any more.
    state.bots = [...state.bots, bot("x", "Otto", { config: { officeTeam: bake.id, officeRole: "b-0tt0bb" } })]
    expect((await own.create(deps, bake.id, asked.next)).ok).toBe(false)
    expect(log).toEqual([])
  })

  test("each bot is saved as it comes, one that fails does not stop the rest, and a second try makes only that one", async () => {
    const { deps, log, state, saved } = account(start)
    state.failing.add("Mila")
    const first = await own.create(deps, bake.id, (await own.create(deps, bake.id)).next)
    expect(first).toMatchObject({ ok: false, json: { missing: ["Mila"] } })
    expect(Object.keys(saved().crew[bake.id])).toEqual(["b-0tt0bb"])
    state.failing.clear()
    const again = await own.create(deps, bake.id)
    expect(again.json.counts).toEqual({ all: 2, fresh: 1, reused: 1, open: 0 })
    expect((await own.create(deps, bake.id, again.next)).ok).toBe(true)
    expect(log.filter((l) => l.startsWith("create"))).toEqual(["create Otto", "create Mila"])
    // The seat that was waiting for Mila has her now.
    expect(saved().seats[0].holder.botId).toBe(saved().crew[bake.id]["b-m1l4aa"])
  })

  test("a save from another device while bots are made is kept, and the bots still get their places", async () => {
    const { deps, row, state, saved } = account(start)
    state.onCreate = () => {
      state.onCreate = undefined
      row.metadata = { ...row.metadata, officeRev: "other", officeData: company.pack({ ...saved(), renewals: [{ n: "Oven service" }] }) }
    }
    expect((await own.create(deps, bake.id, (await own.create(deps, bake.id)).next)).ok).toBe(true)
    expect(saved().renewals).toEqual([{ n: "Oven service" }])
    expect(Object.keys(saved().crew[bake.id]).sort()).toEqual(["b-0tt0bb", "b-m1l4aa"])
  })

  test("a planned company is made with its teams, and own teams never go in joined", async () => {
    const { deps, state, saved } = account({ ...start, made: undefined, name: undefined, setup: { ...start.setup, name: "Corner Bakery", off: ["finance"] }, brains: { main: { home: "h", name: "", n: { h: ["", "Company", "all", [["Opens at seven", "You wrote it"]]] }, l: [], s: [], kinds: {} } } })
    const asked = await own.create(deps)
    const teams = asked.json.teams.map((t: any) => t.id)
    expect(teams.slice(0, 2)).toEqual([bake.id, cakes.id])
    expect(teams).not.toContain("finance")
    expect((await own.create(deps, undefined, asked.next)).ok).toBe(true)
    const now = saved()
    expect(now).toMatchObject({ made: true, name: "Corner Bakery", kind: "Bakery", joined: teams.slice(2), futureField: record.futureField })
    expect(now.brains.main.n.h).toEqual(["Corner Bakery", "Company", "all", [["Opens at seven", "You wrote it"]]])
    expect(now.brains.main.kinds.Bake).toEqual({ p: ["Price", "Allergens"], must: null })
    expect(now.crew[cakes.id]["b-p1p0dd"]).toBe("agent-calendar")
    expect(state.bots.find((b) => b.id === "agent-calendar")).toEqual(calendar)
  })
})

test("a job for a team nobody leads asks for a bot", async () => {
  const { deps } = account({ ...record, own: [cakes] })
  const out = await company.giveJob(deps, cakes.id, "Answer the Smith order")
  expect(out.json).toMatchObject({ ok: false, pick: ["Rosa", "Pippo"] })
})
