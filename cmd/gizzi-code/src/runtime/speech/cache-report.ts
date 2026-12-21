/** Only reported usage from completed steps. Never export text, metadata or session ids. */
type Row =
  | { role: "user"; id: string; metadata?: Record<string, unknown> }
  | { role: "assistant"; parentID: string; providerID: string; modelID: string; time: { completed?: number }
      error?: unknown; tokensEstimated?: boolean; summary?: boolean
      tokens: { input: number; cache: { read: number; write: number } } }

export function speechCacheReport(history: Row[]) {
  const modes = new Map<string, string>()
  const groups = new Map<string, { provider: string; model: string; transition: string; steps: number; input: number; read: number; write: number }>()
  const previous = new Map<string, { id: string; mode: string; transition: string }>()
  for (const row of history) {
    if (row.role === "user") {
      modes.set(row.id, row.metadata?.reply_mode === "voice" ? "spoken" : "text")
      continue
    }
    if (!row.time.completed || row.error || row.tokensEstimated || row.summary) continue
    const mode = modes.get(row.parentID)
    if (!mode) continue
    const model = JSON.stringify([row.providerID, row.modelID])
    const prev = previous.get(model)
    const transition = prev?.id === row.parentID ? prev.transition : (prev?.mode ?? "first") + " → " + mode
    previous.set(model, { id: row.parentID, mode, transition })
    const key = JSON.stringify([model, transition])
    const group = groups.get(key) ?? { provider: row.providerID, model: row.modelID, transition, steps: 0, input: 0, read: 0, write: 0 }
    group.steps++
    group.input += row.tokens.input
    group.read += row.tokens.cache.read
    group.write += row.tokens.cache.write
    groups.set(key, group)
  }
  return [...groups.values()]
}
