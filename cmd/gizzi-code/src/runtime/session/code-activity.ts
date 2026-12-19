import z from "zod/v4"
import { Storage } from "@/runtime/session/storage/storage"

// Only mirror Code controls. The owner's full metadata bag may contain credentials.
const label = z.string().min(1).max(512).regex(/^[^\x00-\x1f\x7f]+$/)
const selection = z.object({
  kind: z.enum(["Brain", "Runtime"]), from: label, to: label,
  after: label, position: z.number().int().nonnegative(), at: z.number().int().nonnegative().max(8640000000000000),
})
const flags = z.object({
  completed: z.boolean().optional(), snoozed: z.boolean().optional(),
  settleRule: z.enum(["manual", "idle", "merge"]).optional(), sideChatOf: label.optional(),
})
type Activity = z.infer<typeof flags> & Record<string, unknown>
const pending = new Map<string, Promise<void>>()
const key = (id: string) => ["code_activity", id]

export async function readActivity(id: string): Promise<Activity> {
  try { return await Storage.read<Activity>(key(id)) }
  catch (error) { if (error instanceof Storage.NotFoundError) return {}; throw error }
}

export function switches(data: Activity) {
  return Object.entries(data).filter(([k]) => k.startsWith("codeSwitch_"))
    .flatMap(([, v]) => {
      const parsed = selection.safeParse(v)
      return parsed.success ? [parsed.data] : []
    }).sort((a,b) => a.at - b.at)
}

// Callers resolve the session before using its id for storage.
export async function saveActivity(id: string, raw: unknown) {
  if (!raw || typeof raw !== "object") return
  const patch: Activity = flags.safeParse(raw).data ?? {}
  for (const [k,v] of Object.entries(raw)) {
    if (!/^codeSwitch_[a-f0-9-]{36}$/i.test(k)) continue
    const event = selection.safeParse(v)
    if (event.success) patch[k] = event.data
  }
  if (!Object.keys(patch).length) return
  const work = (pending.get(id) ?? Promise.resolve()).catch(() => {}).then(async () => {
    await Storage.write(key(id), { ...await readActivity(id), ...patch })
  })
  pending.set(id, work)
  try { await work } finally { if (pending.get(id) === work) pending.delete(id) }
}

export async function removeActivity(id: string) {
  await pending.get(id)?.catch(() => {})
  await Storage.remove(key(id))
}
