import path from "node:path"
import { CliAccounts } from "../drivers/cli-accounts"
import { listSubscriptions, profilesRoot } from "../drivers/subscriptions"
import { accountTool, type CatalogTool } from "@/runtime/providers/discovery/subprocess"
import { switchAccount, threadAccounts } from "./accounts"

/**
 * The older `/session/:id/subscriptions` shape, for clients that don't know
 * `/accounts` yet: accounts are names, "main" is the default login, and an
 * adopted folder keeps its folder name.
 */
function names(tool: CatalogTool): Map<string, string> {
  const out = new Map([["main", "default"]])
  for (const row of CliAccounts.list(tool)) {
    if (!row.home) continue
    const folder = path.dirname(row.home) === profilesRoot(tool.bin) ? path.basename(row.home) : undefined
    const name = (folder ?? row.label).slice(0, 60)
    // Two accounts with one label: the second goes by its id, so a name never means two logins.
    out.set(out.has(name) ? row.id : name, row.id)
  }
  return out
}

export async function subscriptions(sessionID: string) {
  const view = await threadAccounts(sessionID).catch((error) => {
    // No reading from the web gateway: these clients never listed web accounts.
    if (error?.name === "FabricError") return undefined
    throw error
  })
  if (!view || view.kind !== "cli" || view.tier !== "multi" || view.blocked) return { accounts: [] as string[] }
  const tool = accountTool(view.provider!)!
  const byName = names(tool)
  const ready = new Set(view.accounts.filter((a) => a.authenticated).map((a) => a.id))
  const listed = [...byName].filter(([, id]) => ready.has(id)).map(([name]) => name)
  // No accounts.json (gizzi without allternit-api): the folders themselves.
  const accounts = CliAccounts.index() ? listed : [...new Set([...listed, ...await listSubscriptions(tool.id)])]
  const current = [...byName].find(([, id]) => id === view.current)?.[0] ?? view.current
  return {
    provider: view.provider, tool: tool.bin, current, revision: view.revision, paused: view.paused,
    approaching: view.approaching, resetAt: view.resetAt ?? undefined, accounts,
  }
}

export async function switchSubscription(sessionID: string, name: string, revision: string) {
  const provider = (await threadAccounts(sessionID)).provider
  const tool = provider ? accountTool(provider) : undefined
  if (!tool?.accountHomeEnv) return false
  const id = names(tool).get(name)
  if (!id && CliAccounts.index()) return false
  return (await switchAccount(sessionID, id ?? { name }, revision)).switched
}
