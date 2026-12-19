import { execFile } from "node:child_process"
import { promisify } from "node:util"
import { realpath, lstat } from "node:fs/promises"
import { resolve, sep } from "node:path"
import { parsePatch } from "diff"
import { Instance } from "@/runtime/context/project/instance"
import { Session } from "@/runtime/session"

export const reviewScopes = ["working", "staged", "turn", "latest", "main"] as const
export type ReviewScope = typeof reviewScopes[number]

export async function reviewChanges(sessionID: string, scope: ReviewScope) {
  const session = await Session.get(sessionID)
  if (session.projectID !== Instance.project.id) throw new Error("Open this session in its own project.")
  if (scope === "turn") {
    const messages = await Session.messages({ sessionID })
    // A noReply note isn't a new turn. Resolve the actual assistant's parent.
    const reply = messages.slice().reverse().find(m => m.info.role === "assistant" && m.info.time.completed && !m.info.error)?.info
    if (reply?.role !== "assistant") return []
    const user = messages.find(m => m.info.id === reply.parentID)?.info
    if (user?.role !== "user") return []
    const snapshot = user.summary?.diffs ?? []
    if (snapshot.length) return snapshot
    const files = new Map<string, string[]>()
    for (const message of messages) {
      if (message.info.role !== "assistant" || message.info.parentID !== user.id || message.info.error) continue
      for (const part of message.parts) {
        if (part.type !== "tool" || part.state.status !== "completed") continue
        const { metadata, input } = part.state
        const filediff = metadata?.filediff
        const name = filediff && typeof filediff === "object" && "file" in filediff ? filediff.file : input.filePath
        const patch = metadata?.diff
        if (typeof name !== "string" || typeof patch !== "string" || !/^@@ /m.test(patch)) continue
        files.set(name, [...(files.get(name) ?? []), patch])
      }
    }
    return [...files].map(([file, patches]) => patchEntry(patches.join("\n"), file))
  }
  const cwd = await realpath(Instance.directory)
  if (cwd !== await realpath(session.directory)) throw new Error("Open the session's working folder to compare files.")
  const git = async (args: string[]) => (await promisify(execFile)("git", [
    "-c", "core.quotepath=off", "--no-pager", ...args,
  ], { cwd, encoding: "utf8", timeout: 15000, maxBuffer: 8 * 1024 * 1024 })).stdout
  let base = "main"
  if (scope === "main") {
    base = await git(["rev-parse", "--verify", "refs/heads/main"]).then(() => "refs/heads/main", () => "refs/remotes/origin/main")
  }
  const flags = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"]
  const revisions = scope === "main" ? [base + "...HEAD"] : scope === "staged" ? ["--cached"] : []
  const raw = scope === "latest"
    ? await git(["show", "--format=", "--root", "--first-parent", ...flags, "HEAD", "--"])
    : await git(["diff", ...flags, ...revisions, "--"])
  const result = raw.split(/(?=^diff --git )/m).filter(Boolean).map(raw => patchEntry(raw))
  if (scope !== "working") return result
  const untracked = await git(["ls-files", "--others", "--exclude-standard", "-z"])
  for (const file of untracked.split("\0").filter(Boolean).slice(0, 50)) {
    const path = resolve(cwd, file)
    const stat = await lstat(path).catch(() => null)
    if (!stat?.isFile() || stat.size > 128 * 1024 || !(await realpath(path)).startsWith(cwd + sep)) continue
    // --no-index exits 1 when the paths differ. Never follow link targets.
    const patch = await git(["diff", "--no-index", ...flags, "--", "/dev/null", file])
      .catch(e => { if (e.code === 1 && typeof e.stdout === "string") return e.stdout as string; throw e })
    if (patch) result.push(patchEntry(patch, file))
  }
  return result
}

export function patchEntry(raw: string, path?: string) {
  const patches = parsePatch(raw)
  const patch = patches[0]
  const name = patch?.newFileName === "/dev/null" ? patch.oldFileName : patch?.newFileName
  const file = path || name?.replace(/^[ab]\//, "") || raw.split("\n")[0].replace(/^diff --git .* b\//, "")
  const lines = patches.flatMap(p => p.hunks.flatMap(h => h.lines))
  return { file, before: "", after: "", unified: raw,
    additions: lines.filter(l => l.startsWith("+")).length,
    deletions: lines.filter(l => l.startsWith("-")).length }
}
