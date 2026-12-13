import { createHash } from "node:crypto"
import { execFile } from "node:child_process"
import fs from "node:fs/promises"
import path from "node:path"
import { promisify } from "node:util"

const exec = promisify(execFile)
const MAX_BYTES = 16 * 1024 * 1024
async function git(cwd: string, args: string[]) {
  return (await exec("git", args, { cwd, maxBuffer: MAX_BYTES, timeout: 10_000 })).stdout
}

/** Unknown/oversized inputs never reuse verification. File contents, not mtimes, identify changes. */
export async function verificationInputs(cwd: string): Promise<string | undefined> {
  try {
    const hash = createHash("sha256")
    hash.update(await git(cwd, ["rev-parse", "HEAD"]))
    hash.update(await git(cwd, ["diff", "--no-ext-diff", "--no-textconv", "--binary", "HEAD"]))
    const names = (await git(cwd, ["ls-files", "--others", "--exclude-standard", "-z"])).split("\0").filter(Boolean).sort()
    let bytes = 0
    for (const name of names) {
      const filename = path.resolve(cwd, name)
      if (!filename.startsWith(path.resolve(cwd) + path.sep)) return
      const stat = await fs.lstat(filename)
      if (!stat.isFile() && !stat.isSymbolicLink()) return
      bytes += stat.size
      if (bytes > MAX_BYTES) return
      const content = stat.isSymbolicLink() ? Buffer.from(await fs.readlink(filename)) : await fs.readFile(filename)
      hash.update(JSON.stringify([name, content.length])).update(content)
    }
    return hash.digest("hex")
  } catch { return undefined }
}

/** Workspace build ownership is independent of model capability or Guidance. */
export async function verificationOwnedByTrain(cwd: string): Promise<boolean> {
  if (process.env.ALLTERNIT_BUILD_TRAIN === "1") return false
  try {
    const remote = (await git(cwd, ["remote", "get-url", "origin"])).trim()
    return /[/:]Allternit\/(allternit-platform|allternit-ai|freeweights|studio-engines)(?:\.git)?$/i.test(remote)
  } catch { return false }
}
