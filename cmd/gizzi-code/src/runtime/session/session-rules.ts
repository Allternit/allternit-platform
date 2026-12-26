import type { StepRule } from "@/runtime/drivers/step-limits"

/**
 * A session's own permission rules. A session that doesn't exist has none; one that can't be read
 * throws, so nothing runs as if it had none.
 */
export async function sessionRules(sessionID: string): Promise<StepRule[] | undefined> {
  // Loaded on use: the session store pulls in most of the runtime.
  const [{ Session }, { NotFoundError }] = await Promise.all([import("@/runtime/session"), import("@/runtime/session/storage/db")])
  try {
    return (await Session.get(sessionID)).permission as StepRule[] | undefined
  } catch (error) {
    if (NotFoundError.isInstance(error)) return undefined
    throw error
  }
}
