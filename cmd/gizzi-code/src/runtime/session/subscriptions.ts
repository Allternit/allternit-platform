import { Session } from "@/runtime/session"
import { SessionPause } from "./pause"
import { MessageV2 } from "./message-v2"
import { SessionStatus } from "./status"
import { selection, listSubscriptions, saveSelection, supported, providers } from "../drivers/subscriptions"
import { CliAccounts } from "../drivers/cli-accounts"

const switching = new Set<string>()

async function snapshot(sessionID: string) {
  const session = await Session.get(sessionID)
  if (session.parentID || SessionStatus.get(sessionID).type !== "idle") return
  const pause = session.paused
  if (pause && (!["quota", "rate_limit", "limit_hit"].includes(pause.reason) || pause.until <= Date.now())) return
  let model = session.defaultModel?.providerID
  let turn = ""
  let botAccount: string | undefined
  for await (const item of MessageV2.stream(sessionID)) {
    if (item.info.role !== "user") continue
    model = item.info.model.providerID
    turn = item.info.id
    botAccount = item.info.bot?.cliAccountId
    break
  }
  if (!model || !supported(model) || (pause && (pause.providerID !== model || !turn))) return
  const selected = await selection(sessionID, model)
  const current = selected?.name ?? (CliAccounts.env(model, undefined, botAccount) ? null : "main")
  const revision = [model, turn, pause?.at ?? 0, selected?.generation ?? "initial"].join(":")
  const limit = session.limit
  const approaching = !pause && limit?.providerID === model && limit.state === "approaching" &&
    (!limit.resetAt || limit.resetAt > Date.now()) && (!selected || selected.name === "main")
  return { provider: model, tool: providers[model].bin, current, revision, paused: !!pause, pauseAt: pause?.at,
    approaching, resetAt: pause?.until ?? (approaching ? limit?.resetAt : undefined) }
}

export async function subscriptions(sessionID: string) {
  const view = await snapshot(sessionID)
  if (!view) return { accounts: [] as string[] }
  const accounts = await listSubscriptions(view.provider)
  if (accounts.length) {
    const { RuntimeService } = await import("../runtime-service")
    const target = (await RuntimeService.list()).find(r => r.agentClis.some(cli => cli.name === view.provider))
    if (target && target.transport !== "local") return { accounts: [] as string[] }
  }
  return { ...view, accounts }
}

export async function switchSubscription(sessionID: string, name: string, revision: string) {
  if (switching.has(sessionID)) return false
  switching.add(sessionID)
  try {
    const view = await subscriptions(sessionID)
    if (!("revision" in view) || view.revision !== revision || view.current === name || !view.accounts.includes(name)) return false
    const latest = await snapshot(sessionID)
    if (!latest || latest.revision !== revision) return false
    await saveSelection(sessionID, latest.provider, name)
    if (!latest.paused) {
      const { SessionLimit } = await import("./limit")
      SessionLimit.clear(sessionID)
    } else {
      void SessionPause.resume(sessionID, { expectedPauseAt: latest.pauseAt }).catch(error => console.warn("Subscription resume failed", error))
    }
    return true
  } finally {
    switching.delete(sessionID)
  }
}
