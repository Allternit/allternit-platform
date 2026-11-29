// @ts-nocheck
import { describe, expect, test } from "bun:test"
import {
  botTemplates,
  routinesNote,
  teamSummaryLines,
  teamTemplates,
  templateToCreateBotInput,
} from "@/runtime/bots/template-catalog"
import { validateBotName } from "@/runtime/bots/bot-store"

describe("template-catalog", () => {
  test("maps a template to createBot input", () => {
    const t = {
      id: "code-reviewer", name: "Code Reviewer", tagline: "Reviews diffs.", description: "",
      instructions: "You review diffs.", routines: [],
    }
    expect(templateToCreateBotInput(t)).toEqual({
      name: "code-reviewer", title: "Code Reviewer", description: "Reviews diffs.", soul: "You review diffs.",
    })
  })

  test("every catalog bot id is a valid bot name", () => {
    expect(botTemplates().length).toBeGreaterThan(0)
    for (const t of botTemplates()) expect(() => validateBotName(templateToCreateBotInput(t).name)).not.toThrow()
  })

  test("routines are described, never installed", () => {
    const t = { id: "a", name: "A", tagline: "", description: "", instructions: "", routines: [
      { id: "r", label: "Daily triage", cron: "0 9 * * *", event: null, prompt: "p", scheduleLabel: "daily at 9am" },
    ] }
    expect(routinesNote(t)).toBe(`Routines: Daily triage (daily at 9am). Not installed yet — turn them on in the app, or add one with: gizzi agents bot routine add ${t.id} --schedule <cron> --prompt <text>`)
    expect(routinesNote({ ...t, routines: [] })).toBe("")
  })

  test("team summary ends with the app line", () => {
    const team = teamTemplates()[0]
    const lines = teamSummaryLines(team)
    expect(lines.at(-1)).toBe("Start teams in the Allternit app")
    expect(lines[1].startsWith("Bots: ")).toBe(true)
  })
})
