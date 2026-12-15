import { cmd } from "./cmd"
import { platformRequest } from "@/runtime/bots/platform-api"
import * as prompts from "@clack/prompts"
import { spawn } from "node:child_process"
import { existsSync } from "node:fs"
import os from "node:os"
import path from "node:path"

export type Choices = { accounts: string[]; tool?: string; current?: string; revision?: string; paused?: boolean }
export function threadAccounts(id: string) {
  return platformRequest<Choices>("GET", "/api/v1/agent-sessions/" + encodeURIComponent(id) + "/subscriptions")
}
export function useAccount(id: string, revision: string, name: string) {
  return platformRequest("POST", "/api/v1/agent-sessions/" + encodeURIComponent(id) + "/subscriptions",
    { revision, name, shareRecentText: true })
}

export const SubsCommand = cmd({
  command: "subs [tool] [profile]",
  describe: "pick a coding subscription or switch one thread with --session",
  builder: yargs => yargs.positional("tool", { type: "string" }).positional("profile", { type: "string" })
    .option("session", { type: "string", describe: "Allternit session id" }),
  async handler(args) {
    if (args.session) {
      const view = await threadAccounts(args.session)
      const options = view.accounts.filter(name => name !== view.current).map(name => ({ label: name, value: name }))
      if (!view.revision || !options.length) return prompts.log.info("No other signed-in subscription for this thread.")
      const name = await prompts.select({
        message: (view.paused ? "Continue" : "Switch") + " with " + view.tool + ". Shares recent text and project access.",
        options,
      })
      if (!prompts.isCancel(name)) {
        await useAccount(args.session, view.revision, name)
        prompts.log.success("Selected " + name + " for this thread.")
      }
      return
    }
    const picker = path.join(os.homedir(), ".local", "bin", "subs")
    if (!existsSync(picker)) throw new Error("Install the local subs picker or use gizzi subs --session SESSION_ID.")
    const argv = [args.tool, args.profile].filter((s): s is string => typeof s === "string")
    await new Promise<void>((resolve, reject) => {
      const child = spawn(picker, argv, { stdio: "inherit" })
      child.on("error", reject)
      child.on("exit", code => code === 0 ? resolve() : reject(new Error("Picker exited without completing.")))
    })
  },
})
