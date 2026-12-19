import { execFile } from "node:child_process"
import { promisify } from "node:util"
import { parsePatch } from "diff"
import { Instance } from "@/runtime/context/project/instance"
import { Session } from "@/runtime/session"
import { realpath } from "node:fs/promises"

export const reviewScopes = ["working", "turn", "latest", "main"] as const
export type ReviewScope = typeof reviewScopes[number]

export async function reviewChanges(sessionID: string, scope: ReviewScope) {
  const session = await Session.get(sessionID)
  if (session.projectID !== Instance.project.id) throw new Error("Open this session in its own project.")
  if (scope === "turn") {
    const messages = await Session.messages({ sessionID })
    const last = messages.reverse().find(m => m.info.role === "user")?.info
    return last?.role === "user" ? last.summary?.diffs ?? [] : []
  }
  // Never run Git in a directory supplied by a query or a different session.
  const cwd = await realpath(Instance.directory)
  if (cwd !== await realpath(session.directory)) throw new Error("Open the session's working folder to compare files.")
  const revisions = scope === "latest" ? ["HEAD^", "HEAD"] : scope === "main" ? ["main...HEAD"] : []
  const { stdout } = await promisify(execFile)("git", [
    "diff", "--no-ext-diff", "--no-textconv", "--no-color", "-M", ...revisions, "--",
  ], { cwd, encoding: "utf8", timeout: 15000, maxBuffer: 8 * 1024 * 1024 })
  return stdout.split(/(?=^diff --git )/m).filter(Boolean).map(raw => {
    const patch = parsePatch(raw)[0]
    const name = patch?.newFileName === "/dev/null" ? patch.oldFileName : patch?.newFileName
    const file = name?.replace(/^[ab]\//, "") || raw.split("\n")[0].replace(/^diff --git .* b\//, "")
    const lines = patch?.hunks.flatMap(h => h.lines) ?? []
    return { file, before: "", after: "", unified: raw,
      additions: lines.filter(l => l.startsWith("+")).length,
      deletions: lines.filter(l => l.startsWith("-")).length }
  })
}
