/** Runtime Projects contracts; never resolve virtual mount IDs as Files items. */
import { createHash } from "node:crypto"
import { Drive, FilesError, openDrive } from "@/cli/files/drive"

export type Target = { kind: string; id: string }
export type Mount = { id: string; label: string; targets: Target[]; status: string; [key: string]: unknown }
export type RuntimeCall = <T>(method: string, path: string, body?: unknown) => Promise<T>
export const enc = encodeURIComponent
export const runtimeCall = (drive: Drive): RuntimeCall => drive.runtimeJson.bind(drive)
export type TrashPage = { items: { id: string; kind: string; name: string }[]; next_cursor?: string | null; coverage: Record<string, boolean>; warnings: string[] }

export class ProjectsClient {
  constructor(readonly call: RuntimeCall) {}
  trash(kind?: string, cursor?: string) {
    const q = new URLSearchParams()
    if (kind) q.set("kind", kind)
    if (cursor) q.set("cursor", cursor)
    return this.call<TrashPage>("GET", `/trash?${q}`)
  }
  restore(kind: string, id: string) { return this.call("POST", `/trash/${enc(kind)}/${enc(id)}/restore`) }
  purge(kind: string, id: string) { return this.call("DELETE", `/trash/${enc(kind)}/${enc(id)}`) }
  empty() { return this.call("DELETE", "/trash") }
  mounts() { return this.call<{ mounts: Mount[] }>("GET", "/drive/mounts") }
  sources() { return this.call<unknown[]>("GET", "/drive/sources") }
  mount(source: string, path = "", label?: string) {
    return this.call<Mount>("POST", "/drive/mounts", { source_id: source, path, label, access: "read", targets: [] })
  }
  unmount(id: string) { return this.call("DELETE", `/drive/mounts/${enc(id)}`) }
  files(id: string, offset = 0, limit = 200) { return this.call("GET", `/drive/mounts/${enc(id)}/files?offset=${offset}&limit=${limit}`) }
  search(id: string, query: string) { return this.call("POST", `/drive/mounts/${enc(id)}/search`, { query }) }
  read(id: string, file: string) { return this.call<{ text: string; name: string; truncated: boolean }>("GET", `/drive/mounts/${enc(id)}/files/${enc(file)}/text`) }
  /** Server checks canonical ownership even when the session has zero mounts. */
  async sessionMounts(sessionID: string) {
    return this.call<{ mounts: Mount[] }>("POST", "/bot-routing/drive/mounts", { sessionId: sessionID })
  }
  async context(sessionID: string, action: "list" | "add" | "remove", mountID?: string) {
    const scoped = await this.sessionMounts(sessionID)
    if (action === "list") return scoped
    const { mounts } = await this.mounts()
    const mount = mounts.find(m => m.id === mountID)
    if (!mount) throw new FilesError("not_found", 404, "Drive mount not found")
    const targets = sessionTargets(mount.targets, sessionID, action === "add")
    return this.call<Mount>("PATCH", `/drive/mounts/${enc(mount.id)}`, { targets })
  }
}

export function sessionTargets(targets: Target[], sessionID: string, add: boolean): Target[] {
  const others = targets.filter(t => !(t.kind === "session" && t.id === sessionID))
  return add ? [...others, { kind: "session", id: sessionID }] : others
}

export async function requireDestructiveConfirmation(args: { yes?: boolean; json?: boolean }, question: string,
  interactive: boolean, ask: (question: string) => Promise<string>): Promise<void> {
  if (args.yes === true) return
  if (!args.json && interactive && /^(y|yes)$/i.test((await ask(`${question} [y/N] `)).trim())) return
  throw new FilesError("confirmation_required", 400, "Permanent deletion requires --yes or an explicit interactive confirmation.")
}

export async function openCitationProjects(computer: string): Promise<ProjectsClient> {
  const drive = await openDrive(computer)
  if (computer !== "this" && drive.computerId !== computer)
    throw new FilesError("citation_unavailable", 409, "The original citation runtime identity could not be confirmed.")
  return new ProjectsClient(runtimeCall(drive))
}

/** Reference data is a locator, never an authority. Open exactly its original runtime. */
export async function readDriveCitation(ref: string, open: (runtime: string) => Promise<ProjectsClient>) {
  const match = /^file:gdrive:([^:]+):([^:]+):([^:]+):([a-f0-9]{64})$/.exec(ref)
  if (!match) throw new FilesError("invalid_citation", 400, "Invalid mounted Drive citation")
  const [, runtime, mount, file, hash] = match
  const result = await (await open(runtime === "local" ? "this" : runtime)).read(mount, file)
  if (createHash("sha256").update(result.text, "utf8").digest("hex") !== hash)
    throw new FilesError("citation_changed", 409, "This Drive file changed since it was cited. Read the latest text explicitly with gizzi files drive read.")
  return result
}
