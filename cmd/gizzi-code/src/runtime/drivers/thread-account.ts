import { accountTool } from "@/runtime/providers/discovery/subprocess"
import { isFabricProviderID } from "@/runtime/providers/fabric/client"
import type { QuotaAccount } from "@/runtime/providers/quota"
import { CliAccounts } from "./cli-accounts"
import { webAccount } from "./subscriptions"
import { threadPick } from "./thread-root"

export type ThreadQuotaAccount = { account?: QuotaAccount } | { unavailable: true }

/**
 * Whose usage counts for this thread on this provider: the account its turns
 * run on. `unavailable` = that account can't be used, so there is no reading;
 * another login's numbers are never shown in its place.
 */
export async function threadQuotaAccount(sessionID: string, providerID: string): Promise<ThreadQuotaAccount> {
  try {
    if (isFabricProviderID(providerID)) {
      const pick = await threadPick(sessionID, providerID)
      if (pick?.id) return { account: { id: pick.id } }
      const last = await webAccount(sessionID)
      return last?.provider === providerID ? { account: { id: last.account } } : {}
    }
    if (!accountTool(providerID)?.accountHomeEnv) return {}
    return { account: CliAccounts.quotaAccount(await CliAccounts.resolve(providerID, { sessionID })) }
  } catch {
    return { unavailable: true }
  }
}
