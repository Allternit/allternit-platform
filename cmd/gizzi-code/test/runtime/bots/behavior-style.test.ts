import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import { readFileSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { tmpdir } from "../../fixture/fixture"
import {
  STYLE_FIELDS,
  soulBody,
  soulStyle,
  stopLine,
  styleBlock,
  styleOver,
  writeSoulStyle,
} from "../../../src/runtime/bots/behavior-style"
import { botDir, createBot, readSoul, readSoulStyle, writeSoulStyleFor } from "../../../src/runtime/bots/bot-store"

let tmp: { path: string }

beforeAll(async () => {
  tmp = await tmpdir()
  process.env.GIZZI_CONFIG_DIR = join(tmp.path, ".gizzi")
})

afterAll(() => {
  delete process.env.GIZZI_CONFIG_DIR
  rmSync(tmp.path, { recursive: true, force: true })
})

describe("styleBlock", () => {
  test("default adds nothing", () => {
    expect(styleBlock({})).toBeUndefined()
    expect(
      styleBlock({ warmth: "default", enthusiasm: "default", headers: "default", emoji: "default", instructions: "  " }),
    ).toBeUndefined()
  })

  test("each non-default stop adds exactly its one line", () => {
    for (const field of STYLE_FIELDS) {
      for (const stop of ["less", "more"] as const) {
        const block = styleBlock({ [field]: stop })
        expect(block).toBe(stopLine(field, stop))
        expect(block!.split("\n")).toHaveLength(1)
      }
    }
    expect(styleBlock({ warmth: "more" })).toBe("Be warm and personable.")
  })

  test("instructions go in verbatim inside a delimited block", () => {
    expect(styleBlock({ instructions: "Sign off as *Ada*.\nNo jargon." })).toBe(
      "<behavior_instructions>\nSign off as *Ada*.\nNo jargon.\n</behavior_instructions>",
    )
  })
})

describe("styleOver", () => {
  test("bot fields win; unset fields inherit the user's", () => {
    const user = { warmth: "more", emoji: "less", instructions: "user text" } as const
    const eff = styleOver({ emoji: "more", headers: "default" }, user)
    expect(eff).toEqual({ warmth: "more", emoji: "more", headers: "default", instructions: "user text" })
    expect(styleOver({ instructions: "bot text" }, user).instructions).toBe("bot text")
  })
})

describe("SOUL front matter", () => {
  test("SOUL without front matter still loads", () => {
    const soul = "# SOUL — ada\n\nBe kind.\n"
    expect(soulStyle(soul)).toEqual({})
    expect(soulBody(soul)).toBe(soul)
  })

  test("write keeps the body and round-trips; clearing removes the front matter", () => {
    const soul = "# SOUL — ada\n\n---\nnot front matter\n"
    const written = writeSoulStyle(soul, { warmth: "less", instructions: 'Line one\nLine "two"' })
    expect(written.startsWith("---\n")).toBe(true)
    expect(soulBody(written)).toBe(soul)
    expect(soulStyle(written)).toEqual({ warmth: "less", instructions: 'Line one\nLine "two"' })
    expect(writeSoulStyle(written, {})).toBe(soul)
  })

  test("bot-store patches the style on disk and leaves the SOUL body intact", async () => {
    await createBot({ name: "styler", title: "Styler", soul: "# SOUL — styler\n\nStay on task.\n" })
    expect(await readSoulStyle("styler")).toEqual({})
    await writeSoulStyleFor("styler", { emoji: "less", warmth: "more" })
    const after = await writeSoulStyleFor("styler", { warmth: "default", instructions: "Be brief." })
    expect(after).toEqual({ emoji: "less", warmth: "default", instructions: "Be brief." })
    expect(soulBody((await readSoul("styler"))!)).toBe("# SOUL — styler\n\nStay on task.\n")
    // A hand-written YAML block scalar parses too.
    writeFileSync(join(botDir("styler"), "SOUL.md"), "---\nstyle:\n  headers: more\n---\nBody\n")
    expect(await readSoulStyle("styler")).toEqual({ headers: "more" })
    expect(readFileSync(join(botDir("styler"), "SOUL.md"), "utf8")).toContain("Body")
  })
})
