import type { Argv } from "yargs"
import readline from "node:readline"
import { cmd } from "./cmd"
import { FilesError, openDrive } from "@/cli/files/drive"
import { ProjectsClient, requireDestructiveConfirmation, runtimeCall } from "@/cli/projects/client"

export const projectsOptions = (y: Argv) => y.option("json", { type: "boolean" }).option("computer", { type: "string", alias: "c" })
export function askProjects(question: string): Promise<string> {
  const rl = readline.createInterface({ input: process.stdin, output: process.stderr })
  return new Promise(resolve => rl.question(question, answer => { rl.close(); resolve(answer) }))
}
export async function projectsRun(args: any, work: () => Promise<unknown>) {
  try {
    const result = await work()
    process.stdout.write(JSON.stringify(result, null, 2) + "\n")
  } catch (error) {
    const err = error instanceof FilesError ? error : new FilesError("unavailable", 0, String((error as Error).message ?? error))
    const text = args.json ? JSON.stringify(err.toJSON()) : `${err.code}: ${err.message}`
    ;(args.json ? process.stdout : process.stderr).write(text + "\n")
    process.exitCode = err.code === "flag_off" ? 2 : 1
  }
}
export const selectedProjects = async (args: any) => new ProjectsClient(runtimeCall(await openDrive(args.computer)))
export const confirmProjects = (args: any, question: string) => requireDestructiveConfirmation(args, question, !!process.stdin.isTTY && !!process.stderr.isTTY, askProjects)

export const TrashCommand = cmd({
  command: "trash",
  describe: "runtime trash: list, restore, permanent-delete, empty",
  builder: (y: Argv) => y
    .command(cmd({ command: "list", builder: (y: Argv) => projectsOptions(y).option("kind", { type: "string" }).option("cursor", { type: "string" }).option("all", { type: "boolean", describe: "follow all available pages; coverage warnings still apply" }),
      handler: (a: any) => projectsRun(a, async () => {
        const client = await selectedProjects(a)
        const pages = []; const seen = new Set<string>(); let cursor = a.cursor
        do {
          const page = await client.trash(a.kind, cursor); pages.push(page)
          if (!a.all || !page.next_cursor) break
          if (seen.has(page.next_cursor)) throw new FilesError("bad_cursor", 502, "Runtime repeated a trash cursor; listing is incomplete")
          seen.add(page.next_cursor); cursor = page.next_cursor
        } while (true)
        return a.all ? { pages } : pages[0]
      }) }))
    .command(cmd({ command: "restore <kind> <id>", builder: projectsOptions,
      handler: (a: any) => projectsRun(a, async () => (await selectedProjects(a)).restore(a.kind, a.id)) }))
    .command(cmd({ command: "permanent-delete <kind> <id>", aliases: ["purge"], builder: (y: Argv) => projectsOptions(y).option("yes", { type: "boolean", describe: "confirm irreversible deletion" }),
      handler: (a: any) => projectsRun(a, async () => { await confirmProjects(a, `Permanently delete ${a.kind} ${a.id}?`); return (await selectedProjects(a)).purge(a.kind, a.id) }) }))
    .command(cmd({ command: "empty", builder: (y: Argv) => projectsOptions(y).option("yes", { type: "boolean", describe: "confirm irreversible deletion of all trash" }),
      handler: (a: any) => projectsRun(a, async () => { await confirmProjects(a, "Permanently empty this computer's trash, including cloud spaces?"); return (await selectedProjects(a)).empty() }) }))
    .demandCommand(1),
  handler: () => {},
})
