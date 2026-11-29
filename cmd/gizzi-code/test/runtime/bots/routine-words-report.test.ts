import { describe, expect, test } from "bun:test"
import { eventWords, scheduleWords, templateRoutineWords } from "@/runtime/bots/routine-words"
import { fetchReportLine, formatReportLine } from "@/runtime/bots/report-card"

describe("routine words", () => {
  test("event labels", () => {
    expect(eventWords("pull_request.merged")).toBe("when a pull request merges")
    expect(eventWords("pull_request.opened")).toBe("when a pull request opens")
    expect(eventWords("booking.created")).toBe("when a booking comes in")
    expect(eventWords("deploy.failed")).toBe("when deploy failed happens")
  })
  test("template note for event routine", () => {
    const w = templateRoutineWords({ cron: null, event: "pull_request.merged", scheduleLabel: null })
    expect(w).toBe("runs in the Allternit app when a pull request merges (needs a GitHub webhook there)")
    expect(w).not.toMatch(/once|manual/i)
  })
  test("cron routine keeps its label", () => {
    expect(templateRoutineWords({ cron: "0 9 * * *", event: null, scheduleLabel: "daily at 9am" })).toBe("daily at 9am")
  })
  test("list row event schedule", () => {
    expect(scheduleWords({ type: "event", event: "booking.created" }, () => "x")).toBe("when a booking comes in")
    expect(scheduleWords({ type: "cron" }, () => "Daily")).toBe("Daily")
  })
})

describe("report line", () => {
  test("format", () => {
    expect(formatReportLine({ prs: { opened: 4, merged: 3, closed: 1 } })).toBe("PRs: 4 opened, 3 merged, 1 closed")
    expect(formatReportLine({ prs: { opened: 0, merged: 0, closed: 0 } })).toBe("")
    expect(formatReportLine(null)).toBe("")
  })
  test("no server id, 404 or offline show nothing", async () => {
    const boom = (async () => {
      throw new Error("404")
    }) as never
    expect(await fetchReportLine(null)).toBe("")
    expect(await fetchReportLine("b1", boom)).toBe("")
  })
  test("fetches the contract path", async () => {
    let seen = ""
    const ok = (async (_m: string, path: string) => {
      seen = path
      return { prs: { opened: 2, merged: 1, closed: 0 } }
    }) as never
    expect(await fetchReportLine("b 1", ok)).toBe("PRs: 2 opened, 1 merged, 0 closed")
    expect(seen).toBe("/api/v1/bots/b%201/report-card?days=30")
  })
})
