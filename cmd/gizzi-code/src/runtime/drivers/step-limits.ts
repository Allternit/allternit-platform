/**
 * A step of an Automation Task on a vendor's own program (`claude-cli`).
 *
 * allternit-api gives the step's session its rules: deny everything, then allow what the step may
 * use, with an `automation_step` rule that says so (cmd/allternit-api/src/flow/driver.rs
 * `closed_rules`, `tool_rules`). gizzi's own tools keep to them. A vendor's program runs its own
 * tools next to gizzi's, so it is started here with those rules in place of its usual ones: it has
 * only the tools listed, and whatever it still asks about is answered by `stepVerdict`.
 *
 * Claude Code is the only program with a permission channel and a tool list to hold it to. Every
 * other program is refused (allternit-api refuses it first).
 */
import { lstatSync, realpathSync } from "node:fs"
import path from "node:path"
import { Catastrophic } from "@/runtime/tools/guard/permission/catastrophic"

export interface StepRule {
  permission: string
  pattern: string
  action: "allow" | "deny" | "ask"
}

export interface StepLimits {
  /** Claude Code's names of the tools the step may use. */
  tools: string[]
}

export const STEP_PERMISSION = "automation_step"

/** gizzi permission → the Claude Code tools it covers. */
const CLAUDE_TOOLS: Record<string, string[]> = {
  read: ["Read"],
  glob: ["Glob"],
  grep: ["Grep"],
  webfetch: ["WebFetch"],
  websearch: ["WebSearch"],
  todowrite: ["TodoWrite"],
  edit: ["Edit", "Write", "NotebookEdit"],
  bash: ["Bash"],
}

/** Where a tool's call says which file or folder it touches. */
const PATH_FIELDS = ["file_path", "notebook_path", "path"]
const FILE_TOOLS = new Set(["Read", "Glob", "Grep", "Edit", "Write", "NotebookEdit"])

export function isStep(rules: readonly StepRule[] | undefined): boolean {
  return !!rules?.some((r) => r.permission === STEP_PERMISSION)
}

/** The last rule that names a tool, or everything, decides. */
export function stepAllows(rules: readonly StepRule[], permission: string): boolean {
  const last = rules.filter((r) => (r.permission === permission || r.permission === "*") && r.pattern === "*").at(-1)
  return last?.action === "allow"
}

/** What a step's program may use; undefined when the session is not a step. */
export function stepLimits(rules: readonly StepRule[] | undefined): StepLimits | undefined {
  if (!rules || !isStep(rules)) return undefined
  return { tools: Object.entries(CLAUDE_TOOLS).flatMap(([permission, tools]) => (stepAllows(rules, permission) ? tools : [])) }
}

/** Whether gizzi's own bridge offers a tool to a step. A script (`mcp_script`) only reaches apps, each call under its own rule. */
export function stepOffersTool(rules: readonly StepRule[], tool: string): boolean {
  if (tool === "mcp_script") return rules.some((r) => r.action === "allow" && r.permission.startsWith("mcp__"))
  return stepAllows(rules, tool)
}

/**
 * Claude Code's flags for a step: none of the person's own settings, hooks, commands or MCP
 * servers; only the step's tools exist; anything it asks about comes to `stepVerdict`.
 */
export function claudeStepFlags(limits: StepLimits): string[] {
  return [
    "--setting-sources", "",
    "--disable-slash-commands",
    "--strict-mcp-config",
    "--permission-mode", "default",
    "--permission-prompt-tool", "stdio",
    "--tools", limits.tools.join(","),
    // Claude reads files in its folder without asking, so the secrets are named here.
    "--settings", JSON.stringify({ permissions: { deny: ["Read(**/.env)", "Read(**/.env.*)"] } }),
  ]
}

const SECRET_FILE = /^\.env(\..+)?$/

/** The answer to a tool the program asks about. Nobody is there to ask. */
export function stepVerdict(
  limits: StepLimits,
  tool: string,
  input: Record<string, unknown> | undefined,
  at: { cwd?: string; bridge?: string },
): { allow: true } | { allow: false; message: string } {
  // gizzi's own tools check the session's rules themselves.
  if (at.bridge && tool.startsWith(`mcp__${at.bridge}__`)) return { allow: true }
  const no = (why: string) => ({ allow: false as const, message: `${tool} was not run: ${why}` })
  if (!limits.tools.includes(tool)) return no("this step of the task may not use it.")
  if (tool === "Bash") {
    const reason = Catastrophic.check(String(input?.command ?? ""))?.reason
    return reason ? no(reason) : { allow: true }
  }
  if (FILE_TOOLS.has(tool)) {
    const target = PATH_FIELDS.map((f) => input?.[f]).find((v): v is string => typeof v === "string" && v !== "")
    if (target !== undefined) {
      if (SECRET_FILE.test(path.basename(target))) return no("secrets stay unread in a task.")
      if (!at.cwd || !inside(at.cwd, target)) return no("a step works only in its own folder.")
    }
    // A Glob pattern can name another folder by itself.
    const pattern = tool === "Glob" ? String(input?.pattern ?? "") : ""
    if (/^[/~]/.test(pattern) || pattern.split("/").includes("..")) return no("a step works only in its own folder.")
  }
  return { allow: true }
}

function inside(folder: string, target: string): boolean {
  // The program reads `~` as the home folder.
  if (target.startsWith("~")) return false
  const to = real(path.resolve(folder, target))
  if (to === undefined) return false
  const from = path.relative(real(path.resolve(folder)) ?? path.resolve(folder), to)
  return from === "" || (from !== ".." && !from.startsWith(`..${path.sep}`) && !path.isAbsolute(from))
}

/** Where a path really leads, links followed for as much of it as exists; undefined when that can't be told. */
function real(target: string): string | undefined {
  try {
    return realpathSync(target)
  } catch {
    // Something is there, but it can't be followed: a link to nothing, or no access.
    if (lstatSync(target, { throwIfNoEntry: false })) return undefined
    const parent = path.dirname(target)
    const above = parent === target ? undefined : real(parent)
    return above === undefined ? undefined : path.join(above, path.basename(target))
  }
}
