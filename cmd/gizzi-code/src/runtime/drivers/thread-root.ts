import * as BotTurn from "@/runtime/bots/bot-turn"
import { NotFoundError } from "@/runtime/session/storage/db"
import { selection, type Selection } from "./subscriptions"

/**
 * The main thread a side thread (subagent, child session) belongs to; the
 * thread itself when it has no parent. An id with no stored session is its
 * own root. Any other failure throws: guessing here could put a side thread
 * on another login.
 */
export async function rootThread(sessionID: string): Promise<string> {
  if (!sessionID.startsWith("ses_")) return sessionID
  // Imported here: the session module reaches back to the drivers.
  const { Session } = await import("@/runtime/session")
  const seen = new Set<string>()
  let id = sessionID
  while (!seen.has(id)) {
    seen.add(id)
    const parent: string | undefined = await Session.get(id).then(
      (s) => s.parentID,
      (error) => {
        if (error instanceof NotFoundError) return undefined
        throw error
      },
    )
    if (!parent) return id
    id = parent
  }
  return id
}

/** The account picked for this provider in the main thread; a side thread always follows it. */
export async function threadPick(sessionID: string, providerID: string): Promise<Selection | undefined> {
  return selection(await rootThread(sessionID), providerID)
}

async function newestBot(sessionID: string) {
  const live = BotTurn.get(sessionID)
  if (live) return live
  const { MessageV2 } = await import("@/runtime/session/message-v2")
  for await (const item of MessageV2.stream(sessionID)) {
    if (item.info.role === "user") return item.info.bot
  }
  return undefined
}

/** The bot whose accounts apply: the thread's own, else its main thread's. */
export async function threadBot(sessionID: string): Promise<BotTurn.BotTurnInfo | undefined> {
  const own = await newestBot(sessionID)
  if (own) return own
  const root = await rootThread(sessionID)
  return root === sessionID ? undefined : newestBot(root)
}
