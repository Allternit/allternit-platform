// What a list of stored messages cost. Shared by the root session and its child agents.
export interface Usage {
  cost: number
  tokens: number
  /** False when any reply has no recorded price. `cost` is then only a part of the total. */
  costKnown: boolean
  tokensKnown: boolean
}

export function usageOf(messages: readonly unknown[]): Usage {
  const u: Usage = { cost: 0, tokens: 0, costKnown: true, tokensKnown: true }
  let replies = 0
  for (const message of messages) {
    const info = (message ?? {}) as Record<string, any>
    if (info.role !== "assistant") continue
    replies++
    u.costKnown &&= typeof info.cost === "number" && Number.isFinite(info.cost) && (info.cost > 0 || info.costKnown === true)
    u.tokensKnown &&= typeof info.tokens?.input === "number" && typeof info.tokens?.output === "number"
    u.cost += Number(info.cost) || 0
    const t = info.tokens ?? {}
    u.tokens += (t.input ?? 0) + (t.output ?? 0) + (t.reasoning ?? 0) + (t.cache?.read ?? 0) + (t.cache?.write ?? 0)
  }
  return replies > 0 ? u : { ...u, costKnown: false, tokensKnown: false }
}

/** Several sessions as one. Unknown in any of them is unknown in the sum. */
export function sumUsage(parts: readonly Usage[]): Usage {
  return parts.reduce<Usage>(
    (s, u) => ({
      cost: s.cost + u.cost,
      tokens: s.tokens + u.tokens,
      costKnown: s.costKnown && u.costKnown,
      tokensKnown: s.tokensKnown && u.tokensKnown,
    }),
    { cost: 0, tokens: 0, costKnown: true, tokensKnown: true },
  )
}
