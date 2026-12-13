import { interpret, fail, LIMITS, id, type CreateTurn, type Language, type Operation, type Turn } from "./client"
export const languages = ["so", "en", "am", "om", "ar", "es"] as const
export function language(value: string): Language {
  if (!(languages as readonly string[]).includes(value)) fail("language-unsupported", "Choose so, en, am, om, ar or es explicitly. There is no English fallback.")
  return value as Language
}
export async function limits(signal?: AbortSignal) {
  const capabilities = await interpret.capabilities(signal)
  const bounded = { ...LIMITS } as { -readonly [K in keyof typeof LIMITS]: number }
  for (const key of Object.keys(LIMITS) as Array<keyof typeof LIMITS>) {
    const advertised = capabilities.limits[key]
    if (!Number.isSafeInteger(advertised) || advertised <= 0) fail("provider-protocol-error", "Server returned invalid media limits.")
    bounded[key] = Math.min(LIMITS[key], advertised)
  }
  return bounded
}
export async function submit(sid: string, body: CreateTurn, key?: string, signal?: AbortSignal): Promise<Turn> {
  const session = await interpret.session(sid, signal)
  const bounded = await limits(signal)
  if (session.state !== "open") fail("invalid-request", "This session is closed. Create a new session.")
  const track = session.tracks.find((track) => track.track === body.track)
  if (!track) fail("invalid-request", "This session has no selected track.")
  if (body.contextIds.length > bounded.contextsPerTurn) fail("invalid-request", "Select at most four contexts.")
  for (const context of body.contextIds) {
    id(context)
    if (!session.contextIds.includes(context)) fail("not-found", "The selected context is not attached to this session.")
  }
  if (body.input?.kind === "text" && (!body.input.text.trim() || Array.from(body.input.text).length > bounded.textChars))
    fail("invalid-request", "Supply nonempty text of at most 8000 characters.")
  if (!body.input && !body.contextIds.length) fail("invalid-request", "Supply text, an audio utterance or attached context IDs.")
  if (body.operation === "follow_up" && !body.parentTurnId) fail("invalid-request", "Follow-up needs --parent from the same session.")
  if (body.parentTurnId) {
    const parent = await interpret.getTurn(sid, body.parentTurnId, signal)
    if (parent.sessionId !== session.id) fail("invalid-request", "Parent turn belongs to another session.")
  }
  return interpret.turn(sid, body, key, signal)
}
export async function waitForTurn(sid: string, turn: Turn, signal?: AbortSignal): Promise<Turn> {
  const deadline = Date.now() + 180_000
  const timeout = AbortSignal.timeout(180_000)
  const boundedSignal = signal ? AbortSignal.any([signal, timeout]) : timeout
  while (["queued", "running"].includes(turn.status) && Date.now() < deadline) {
    boundedSignal.throwIfAborted()
    await new Promise((resolve) => setTimeout(resolve, 1000))
    turn = await interpret.getTurn(sid, turn.id, boundedSignal)
  }
  return turn
}
export function operation(value: string): Operation {
  const normalized = value === "follow-up" ? "follow_up" : value
  if (!["assist", "read", "translate", "explain", "follow_up"].includes(normalized)) fail("invalid-request", "Unknown Interpret operation.")
  return normalized as Operation
}
