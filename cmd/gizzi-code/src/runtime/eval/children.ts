// Sessions a run started for its child agents, at any depth. Session.children is scoped to the
// current project; an eval attempt ran in a temp folder, which is another one, so this reads by parent.
import { Database, asc, eq } from "@/runtime/session/storage/db"
import { MessageTable, SessionTable } from "@/runtime/session/session.sql"
import { usageOf, type Usage } from "./usage"

export interface ChildSession {
  id: string
  agent?: string
  /** A child started with `fork: "all"` holds copies of its parent's messages. Not its own work. */
  copied: Set<string>
  usage: Usage
}

/** Children that took a turn, parents before their own children. */
export function childSessions(rootID: string): ChildSession[] {
  const out: ChildSession[] = []
  const seen = new Set([rootID])
  const queue = [rootID]
  for (let parent = queue.shift(); parent !== undefined; parent = queue.shift()) {
    const rows = Database.use((db) =>
      db
        .select({ id: SessionTable.id, agent: SessionTable.agent_id, created: SessionTable.time_created })
        .from(SessionTable)
        .where(eq(SessionTable.parent_id, parent!))
        .orderBy(asc(SessionTable.time_created), asc(SessionTable.id))
        .all(),
    )
    for (const row of rows) {
      if (seen.has(row.id)) continue
      seen.add(row.id)
      queue.push(row.id)
      const messages = Database.use((db) =>
        db.select({ id: MessageTable.id, data: MessageTable.data }).from(MessageTable).where(eq(MessageTable.session_id, row.id)).all(),
      )
      // A copy keeps the time of its original, which is before the child existed.
      const copied = new Set(messages.filter((m) => m.data.time.created < row.created).map((m) => m.id))
      const own = messages.filter((m) => !copied.has(m.id)).map((m) => m.data)
      if (!own.some((m) => m.role === "assistant")) continue
      out.push({ id: row.id, ...(row.agent ? { agent: row.agent } : {}), copied, usage: usageOf(own) })
    }
  }
  return out
}
