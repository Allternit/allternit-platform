import z from "zod/v4"
import { Tool } from "@/runtime/tools/builtins/tool"
import { Filesystem } from "@/shared/util/filesystem"
import { Ripgrep } from "@/shared/file/ripgrep"

import DESCRIPTION from "@/runtime/tools/builtins/grep.txt"
import { Instance } from "@/runtime/context/project/instance"
import path from "path"
import { realpathSync } from "fs"
import { Config } from "@/runtime/context/config/config"
import { isCredentialPath } from "@/runtime/tools/guard/permission/credential-paths"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { maskCredentialFileLines } from "@/shared/util/secret-redactor"
import { Wildcard } from "@/shared/util/wildcard"
import { assertExternalDirectory } from "@/runtime/tools/builtins/external-directory"

const MAX_LINE_LENGTH = 2000

/** A `.env` file that `read` asks about (credential-paths.ts). Example and template files are not. */
export function isEnvFile(file: string): boolean {
  const name = path.basename(file).toLowerCase()
  return (name === ".env" || name.startsWith(".env.") || name.endsWith(".env")) && isCredentialPath(name)
}

function realPath(file: string): string {
  try {
    return realpathSync(file)
  } catch {
    return file
  }
}

/** The person's own configuration lets `read` open this file without asking. */
async function allowedByPerson(file: string): Promise<boolean> {
  const rules = PermissionNext.fromConfig((await Config.get()).permission ?? {})
  return rules.findLast((r) => Wildcard.match("read", r.permission) && Wildcard.match(file, r.pattern))?.action === "allow"
}

/** The same ask as `read` of this file, so a deny, an ask and an allow mean here what they mean there. */
function askToRead(ctx: Tool.Context, file: string) {
  return ctx.ask({ permission: "read", patterns: [file], always: ["*"], metadata: {} })
}

/**
 * Searches what `read` would show of a credential file: names, no values. The pattern runs over the
 * masked text, so a match can't be used to guess a value.
 */
async function searchMasked(rgPath: string, file: string, pattern: string, signal: AbortSignal): Promise<string[]> {
  const masked = maskCredentialFileLines((await Bun.file(file).text()).split(/\r?\n/)).join("\n")
  const proc = Bun.spawn([rgPath, "-n", "--no-filename", "--field-match-separator=|", "--regexp", pattern, "-"], {
    stdin: new Blob([masked]),
    stdout: "pipe",
    stderr: "pipe",
    signal,
  })
  const output = await new Response(proc.stdout).text()
  await proc.exited
  return output.split(/\r?\n/).filter(Boolean).map((line) => `${file}|${line}`)
}

export const GrepTool = Tool.define("grep", {
  description: DESCRIPTION,
  parameters: z.object({
    pattern: z.string().describe("The regex pattern to search for in file contents"),
    path: z.string().optional().describe("The directory to search in. Defaults to the current working directory."),
    include: z.string().optional().describe('File pattern to include in the search (e.g. "*.js", "*.{ts,tsx}")'),
    output_mode: z
      .enum(["content", "files_with_matches", "count"])
      .optional()
      .describe(
        'What to return. "content" (default) lists matching lines with line numbers. "files_with_matches" lists only file paths. "count" gives the number of matching lines per file.',
      ),
  }),
  async execute(params, ctx) {
    if (!params.pattern) {
      throw new Error("pattern is required")
    }

    await ctx.ask({
      permission: "grep",
      patterns: [params.pattern],
      always: ["*"],
      metadata: {
        pattern: params.pattern,
        path: params.path,
        include: params.include,
        output_mode: params.output_mode,
      },
    })

    let searchPath = params.path ?? Instance.workdir
    searchPath = path.isAbsolute(searchPath) ? searchPath : path.resolve(Instance.workdir, searchPath)
    await assertExternalDirectory(ctx, searchPath, { kind: "directory" })

    const rgPath = await Ripgrep.filepath()
    let lines: string[]
    let hasErrors = false
    if (Filesystem.stat(searchPath)?.isFile() && (isEnvFile(searchPath) || isEnvFile(realPath(searchPath)))) {
      await askToRead(ctx, searchPath)
      lines = await searchMasked(rgPath, searchPath, params.pattern, ctx.abort)
    } else {
      const args = ["-nH", "--hidden", "--no-messages", "--field-match-separator=|", "--regexp", params.pattern]
      if (params.include) {
        args.push("--glob", params.include)
      }
      args.push(searchPath)

      const proc = Bun.spawn([rgPath, ...args], {
        stdout: "pipe",
        stderr: "pipe",
        signal: ctx.abort,
      })

      const output = await new Response(proc.stdout).text()
      const errorOutput = await new Response(proc.stderr).text()
      const exitCode = await proc.exited

      // Exit codes: 0 = matches found, 1 = no matches, 2 = errors (but may still have matches)
      // With --no-messages, we suppress error output but still get exit code 2 for broken symlinks etc.
      // Anything else is a real failure
      if (exitCode !== 0 && exitCode !== 1 && exitCode !== 2) {
        throw new Error(`ripgrep failed: ${errorOutput}`)
      }
      hasErrors = exitCode === 2 && !!output.trim()

      // A search of a folder never shows a .env file, unless the person's configuration lets
      // `read` open it. Naming the file in `path` asks, as `read` does.
      const envFiles = new Set<string>()
      // Handle both Unix (\n) and Windows (\r\n) line endings
      lines = output
        .trim()
        .split(/\r?\n/)
        .filter((line) => {
          const file = line.split("|")[0]!
          if (!isEnvFile(file)) return true
          envFiles.add(file)
          return false
        })
      for (const file of envFiles) {
        if (!(await allowedByPerson(file))) continue
        try {
          await askToRead(ctx, file)
        } catch (e) {
          // This turn's own rules say no, for instance a step of a task.
          if (e instanceof PermissionNext.DeniedError) continue
          throw e
        }
        lines.push(...(await searchMasked(rgPath, file, params.pattern, ctx.abort)))
      }
    }

    const matches = []

    for (const line of lines) {
      if (!line) continue

      const [filePath, lineNumStr, ...lineTextParts] = line.split("|")
      if (!filePath || !lineNumStr || lineTextParts.length === 0) continue

      const lineNum = parseInt(lineNumStr, 10)
      const lineText = lineTextParts.join("|")

      const stats = Filesystem.stat(filePath)
      if (!stats) continue

      matches.push({
        path: filePath,
        modTime: stats.mtime.getTime(),
        lineNum,
        lineText,
      })
    }

    matches.sort((a, b) => b.modTime - a.modTime)

    const mode = params.output_mode ?? "content"
    if (mode !== "content" && matches.length > 0) {
      const counts = new Map<string, number>()
      for (const match of matches) counts.set(match.path, (counts.get(match.path) ?? 0) + 1)
      const files = [...counts.entries()]
      const body =
        mode === "count" ? files.map(([file, n]) => `${file}: ${n}`) : files.map(([file]) => file)
      const header =
        mode === "count"
          ? `Found ${matches.length} matches in ${files.length} files`
          : `Found ${files.length} files`
      const outLines = [header, ...body]
      if (hasErrors) outLines.push("", "(Some paths were inaccessible and skipped)")
      return {
        title: params.pattern,
        metadata: { matches: matches.length, truncated: false },
        output: outLines.join("\n"),
      }
    }

    const limit = 100
    const truncated = matches.length > limit
    const finalMatches = truncated ? matches.slice(0, limit) : matches

    if (finalMatches.length === 0) {
      return {
        title: params.pattern,
        metadata: { matches: 0, truncated: false },
        output: "No files found",
      }
    }

    const totalMatches = matches.length
    const outputLines = [`Found ${totalMatches} matches${truncated ? ` (showing first ${limit})` : ""}`]

    let currentFile = ""
    for (const match of finalMatches) {
      if (currentFile !== match.path) {
        if (currentFile !== "") {
          outputLines.push("")
        }
        currentFile = match.path
        outputLines.push(`${match.path}:`)
      }
      const truncatedLineText =
        match.lineText.length > MAX_LINE_LENGTH ? match.lineText.substring(0, MAX_LINE_LENGTH) + "..." : match.lineText
      outputLines.push(`  Line ${match.lineNum}: ${truncatedLineText}`)
    }

    if (truncated) {
      outputLines.push("")
      outputLines.push(
        `(Results truncated: showing ${limit} of ${totalMatches} matches (${totalMatches - limit} hidden). Consider using a more specific path or pattern.)`,
      )
    }

    if (hasErrors) {
      outputLines.push("")
      outputLines.push("(Some paths were inaccessible and skipped)")
    }

    return {
      title: params.pattern,
      metadata: {
        matches: totalMatches,
        truncated,
      },
      output: outputLines.join("\n"),
    }
  },
})
