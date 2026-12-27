import { expect, test, spyOn } from "bun:test"
import os from "node:os"
import fs from "node:fs"
import path from "node:path"
import { isolate, recentText, subscriptionEnv, listSubscriptions, selection, saveSelection } from "@/runtime/drivers/subscriptions"

test("inherited credentials cannot override a profile", () => {
  const env: Record<string, string> = { CODEX_HOME: "old", OPENAI_API_KEY: "dummy", PATH: "/bin" }
  isolate(env, "CODEX_HOME", "")
  expect(env).toEqual({ PATH: "/bin" })
  expect(() => subscriptionEnv("codex-cli", "../other")).toThrow()
  expect(() => subscriptionEnv("other", "main")).toThrow()
})

test("handoff skips system, tool and reasoning blocks and the current request", () => {
  const text = recentText([{ role:"system", content:"hidden" }, { role:"assistant", content:[{ type:"reasoning", text:"private" },{type:"text",text:"done"}] }, {role:"tool",content:"secret"}, {role:"user",content:"new"}])
  expect(text).toContain("assistant: done")
  expect(text).not.toMatch(/hidden|private|secret|new/)
})

test("different threads and tools do not share choices", async () => {
  await saveSelection("ses_first", "claude-cli", { name: "main" })
  expect((await selection("ses_first", "claude-cli"))?.name).toBe("main")
  expect(await selection("ses_first", "codex-cli")).toBeUndefined()
  expect(await selection("ses_second", "claude-cli")).toBeUndefined()
})

test("rejects linked directories and signed-out profiles", async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(),"subs-test-"))
  const spy = spyOn(os, "homedir").mockReturnValue(home)
  const oldPath = process.env.PATH
  try {
    const root = path.join(home,".allternit","codex-profiles")
    fs.mkdirSync(path.join(root,"second"), { recursive:true,mode:0o700 })
    fs.mkdirSync(path.join(root,"third"), {mode:0o700})
    fs.symlinkSync(path.join(root,"second"),path.join(root,"alias"))
    fs.writeFileSync(path.join(home,"codex"),'#!/bin/sh\ncase "$CODEX_HOME" in *third) exit 1;; esac\necho "Logged in using ChatGPT" >&2\n',{mode:0o700})
    process.env.PATH = home
    expect(await listSubscriptions("codex-cli")).toEqual(["main","second"])
  } finally {
    process.env.PATH = oldPath
    spy.mockRestore()
    fs.rmSync(home,{recursive:true,force:true})
  }
})
