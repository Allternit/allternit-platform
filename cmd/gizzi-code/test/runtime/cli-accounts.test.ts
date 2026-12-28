import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { AccountUnavailableError, CliAccounts } from "@/runtime/drivers/cli-accounts"
import { saveSelection } from "@/runtime/drivers/subscriptions"
import { threadQuotaAccount } from "@/runtime/drivers/thread-account"
import { Instance } from "@/runtime/context/project/instance"
import { Session } from "@/runtime/session"
import { tmpdir } from "../fixture/fixture"

describe("CliAccounts", () => {
  let home: string
  let spy: ReturnType<typeof spyOn>
  beforeEach(() => {
    home = fs.mkdtempSync(path.join(os.tmpdir(), "cli-accounts-"))
    spy = spyOn(os, "homedir").mockReturnValue(home)
  })
  afterEach(() => {
    spy.mockRestore()
    fs.rmSync(home, { recursive: true, force: true })
  })

  function folder(...parts: string[]) {
    const dir = path.join(home, ".allternit", ...parts)
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 })
    return dir
  }
  function account(id: string, tool?: string) {
    const dir = folder("cli-homes", id)
    if (tool) fs.writeFileSync(path.join(dir, ".allternit-cli-tool"), tool)
    return dir
  }
  function write(name: string, value: unknown) {
    fs.writeFileSync(path.join(folder("cli-homes"), name), JSON.stringify(value))
  }

  test("a bot's account for this CLI sets its home", () => {
    const dir = account("ca_claude1", "claude-cli")
    expect(CliAccounts.env("claude-cli", undefined, "ca_claude1")).toEqual({ CLAUDE_CONFIG_DIR: dir })
  })

  test("an adopted login runs in the exact folder it was signed in to", async () => {
    const dir = folder("claude-profiles", "second")
    write("accounts.json", { v: 1, accounts: { ca_0123456789ab: { tool: "claude-cli", home: dir, label: "Work" } } })
    const got = await CliAccounts.resolve("claude-cli", { requested: "ca_0123456789ab" })
    expect(got.env).toEqual({ CLAUDE_CONFIG_DIR: dir })
  })

  test("another CLI's account is skipped (brain switched Claude to Codex)", () => {
    account("ca_claude1", "claude-cli")
    expect(CliAccounts.env("codex-cli", undefined, "ca_claude1")).toBeUndefined()
    write("accounts.json", { v: 1, accounts: { ca_b: { tool: "claude-cli", home: account("ca_b"), label: "B" } } })
    expect(CliAccounts.env("codex-cli", undefined, "ca_b")).toBeUndefined()
  })

  test("an account that can't be used throws and never becomes the default login", () => {
    expect(CliAccounts.env("claude-cli", "default")).toBeUndefined()
    expect(() => CliAccounts.env("claude-cli", undefined, "ca_missing")).toThrow(AccountUnavailableError)
    expect(() => CliAccounts.env("claude-cli", "../escape")).toThrow(AccountUnavailableError)
    write("defaults.json", { "claude-cli": "ca_gone" })
    expect(() => CliAccounts.env("claude-cli")).toThrow(AccountUnavailableError)
    // Open to other users, and a link instead of the folder.
    fs.chmodSync(account("ca_open"), 0o755)
    expect(() => CliAccounts.env("claude-cli", "ca_open")).toThrow(AccountUnavailableError)
    fs.symlinkSync(account("ca_real"), path.join(home, ".allternit", "cli-homes", "ca_link"))
    expect(() => CliAccounts.env("claude-cli", "ca_link")).toThrow(AccountUnavailableError)
  })

  test("picks saved by name still resolve: main is the default, a folder becomes its account", async () => {
    const dir = folder("codex-profiles", "second")
    account("ca_bot", "codex-cli")
    await saveSelection("ses_accounts_main", "codex-cli", { name: "main" })
    await saveSelection("ses_accounts_named", "codex-cli", { name: "second" })
    // The thread's pick wins over the request and the bot.
    const main = await CliAccounts.resolve("codex-cli", { sessionID: "ses_accounts_main", requested: "ca_bot", bot: "ca_bot" })
    expect([main.id, main.env]).toEqual(["default", { CODEX_HOME: "" }])
    expect((await CliAccounts.resolve("codex-cli", { sessionID: "ses_accounts_named" })).env).toEqual({ CODEX_HOME: dir })
    write("accounts.json", { v: 1, accounts: { ca_2: { tool: "codex-cli", home: dir, label: "Second" } } })
    expect((await CliAccounts.resolve("codex-cli", { sessionID: "ses_accounts_named" })).id).toBe("ca_2")
    fs.rmSync(dir, { recursive: true })
    await expect(CliAccounts.resolve("codex-cli", { sessionID: "ses_accounts_named", bot: "ca_bot" })).rejects.toThrow(AccountUnavailableError)
  })

  test("a side thread, however deep, runs on its main thread's pick for that CLI only", async () => {
    const dir = account("ca_main", "claude-cli")
    await using tmp = await tmpdir({ git: true })
    await Instance.provide({
      directory: tmp.path,
      fn: async () => {
        const main = await Session.create({ title: "Main" })
        const side = await Session.create({ title: "Side", parentID: main.id })
        const deeper = await Session.create({ title: "Deeper", parentID: side.id })
        await saveSelection(main.id, "claude-cli", { id: "ca_main" })
        const got = await CliAccounts.resolve("claude-cli", { sessionID: deeper.id })
        expect([got.id, got.env]).toEqual(["ca_main", { CLAUDE_CONFIG_DIR: dir }])
        expect(await threadQuotaAccount(deeper.id, "claude-cli")).toEqual({ account: { id: "ca_main", home: dir } })
        expect((await CliAccounts.resolve("codex-cli", { sessionID: deeper.id })).id).toBe("default")
      },
    })
  })
})
