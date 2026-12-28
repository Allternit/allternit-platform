// Only the built-in verifier produces these. Never promote a tool title,
// arbitrary CLI metadata, or model text to a verified result.
type Call = { sessionID: string; messageID: string; callID?: string }
type Report = {
  library?: { id: string; version: number; sessionId: string }
  certificateId: string
  description: string
  methods: string[]
  confidence: string
}
const key = (call: Call) => JSON.stringify([call.sessionID, call.messageID, call.callID])
const pending = new Map<string, { report: Report; expires: number }>()

export function noteVerifiedCall(call: Call, report: Report) {
  if (!call.callID || !call.messageID || !call.sessionID) return
  const now = Date.now()
  for (const [id, entry] of pending) if (entry.expires <= now) pending.delete(id)
  if (pending.size >= 128) pending.delete(pending.keys().next().value!)
  const id = key(call)
  const entry = { report, expires: now + 60_000 }
  pending.set(id, entry)
  setTimeout(() => {
    if (pending.get(id) === entry) pending.delete(id)
  }, 60_000).unref()
}

export function takeVerifiedCall(call: Call) {
  const id = key(call)
  const entry = pending.get(id)
  pending.delete(id)
  return entry && entry.expires > Date.now() ? entry.report : undefined
}
