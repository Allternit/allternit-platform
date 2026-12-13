type ExportedSession = { messages?: { info?: { role?: string; cost?: number; costKnown?: boolean;
  tokens?: { input?: number; output?: number; reasoning?: number; cache?: { read?: number; write?: number } } } }[] }

export function exportedUsage(data: ExportedSession & { descendants?: ExportedSession[]; descendantsComplete?: boolean }) {
  let cost = 0, tokens = 0, count = 0
  let costKnown = true, tokensKnown = true
  for (const session of [data, ...(data.descendants ?? [])]) {
    for (const message of session.messages ?? []) {
      const info = message.info
      if (info?.role !== "assistant") continue
      count++
      costKnown &&= typeof info.cost === "number" && Number.isFinite(info.cost) && info.cost >= 0 && (info.cost > 0 || info.costKnown === true)
      const t = info.tokens
      tokensKnown &&= !!t && [t.input, t.output].every(value => typeof value === "number" && Number.isFinite(value) && value >= 0)
      cost += typeof info.cost === "number" && Number.isFinite(info.cost) ? info.cost : 0
      tokens += [t?.input, t?.output, t?.reasoning, t?.cache?.read, t?.cache?.write].reduce<number>((sum, value) => sum + (typeof value === "number" && Number.isFinite(value) ? value : 0), 0)
    }
  }
  const complete = Array.isArray(data.descendants) && data.descendantsComplete === true
  return { cost, tokens, costKnown: count > 0 && costKnown && complete,
    tokensKnown: count > 0 && tokensKnown && complete,
    childUsage: complete ? "included" as const : "unknown" as const }
}
