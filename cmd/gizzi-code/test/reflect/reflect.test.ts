import { afterEach, describe, expect, test } from "bun:test"
import { NoEngineError, Reflect, type ReflectStore } from "../../src/runtime/reflect/reflect"

function memStore(initial: Record<string, string> = {}) {
  const files = { ...initial }
  const store: ReflectStore = {
    list: async () => Object.entries(files).map(([path, content]) => ({ path, content })),
    put: async (p, c) => void (files[p] = c),
    remove: async (paths) => void paths.forEach((p) => delete files[p]),
  }
  return { files, store }
}
const session = { title: "Fix the login bug", first_message: "login fails on phone", created: Date.UTC(2026, 10, 20) }
const NOW = new Date("2026-12-05T18:00:00Z")
const answer = JSON.stringify({
  title: "A month of fixing things",
  narrative: "You spent time on login.\n\nYou also asked about memory.",
  topics: [
    { name: "Debugging", description: "Login work.", percent: 50 },
    { name: "Memory", description: "Asked about memory.", percent: 30 },
    { name: "Other", description: "Misc.", percent: 30 },
  ],
  prompts: ["What went well?", "What was hard?", "What next?"],
})

afterEach(() => Reflect.setDepsForTests(undefined))

describe("Reflect", () => {
  test("zero sessions returns the empty shape and never calls the model", async () => {
    let calls = 0
    const { files, store } = memStore()
    Reflect.setDepsForTests({ sessions: async () => [], memory: async () => [], store, now: () => NOW, model: async () => (calls++, answer) })
    const r = await Reflect.generate({ period: "30d" })
    expect(calls).toBe(0)
    expect(r.topics).toEqual([])
    expect(r.text).toBe("")
    expect(Object.keys(files)).toEqual([])
  })

  test("topic percents sum to 100 and the result is stored under reflections/", async () => {
    const { files, store } = memStore()
    Reflect.setDepsForTests({ sessions: async () => [session], memory: async () => ["Likes short answers"], store, now: () => NOW, model: async () => answer })
    const r = await Reflect.generate({ period: "30d" })
    expect(r.topics.reduce((n, t) => n + t.percent, 0)).toBe(100)
    expect(r.prompts).toHaveLength(3)
    expect(Object.keys(files)).toEqual(["reflections/30d-2026-12-05.md"])
    const back = await Reflect.latest("30d")
    expect(back?.title).toBe("A month of fixing things")
    expect(back?.topics.map((t) => t.label)).toEqual(["Debugging", "Memory", "Other"])
    expect(await Reflect.latest("90d")).toBeNull()
  })

  test("delete removes every stored reflection", async () => {
    const { files, store } = memStore({ "reflections/30d-2026-12-01.md": "x", "reflections/90d-2026-12-01.md": "y" })
    Reflect.setDepsForTests({ store })
    expect(await Reflect.remove()).toBe(2)
    expect(Object.keys(files)).toEqual([])
  })

  test("a failing model is no_engine", async () => {
    const { store } = memStore()
    Reflect.setDepsForTests({ sessions: async () => [session], memory: async () => [], store, now: () => NOW, model: async () => { throw new Error("no key") } })
    await expect(Reflect.generate({ period: "30d" })).rejects.toBeInstanceOf(NoEngineError)
  })

  test("normalizePercents handles zeros and rounding", () => {
    expect(Reflect.normalizePercents([{ percent: 1 }, { percent: 1 }, { percent: 1 }]).map((t) => t.percent)).toEqual([34, 33, 33])
    expect(Reflect.normalizePercents([{ percent: 0 }, { percent: 0 }]).reduce((n, t) => n + t.percent, 0)).toBe(100)
  })
})
