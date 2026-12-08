import type { Argv } from "yargs"
import { cmd } from "./cmd"
import { FilesError } from "@/cli/files/drive"
import { filesDriveEnabled, FILES_DRIVE_OFF } from "@/cli/files/flag"
import { readDriveCitation, openCitationProjects } from "@/cli/projects/client"
import { projectsOptions, projectsRun, selectedProjects, confirmProjects } from "./trash"

const run = (args: any, work: () => Promise<unknown>) => projectsRun(args, async () => {
  if (!(await filesDriveEnabled())) throw new FilesError("flag_off", 403, FILES_DRIVE_OFF)
  return work()
})
const verb = (command: string, work: (client: Awaited<ReturnType<typeof selectedProjects>>, args: any) => Promise<unknown>, options = projectsOptions) => cmd({
  command, builder: options, handler: (args: any) => run(args, async () => work(await selectedProjects(args), args)),
})
export const FilesDriveCommand = cmd({
  command: "drive",
  describe: "read-only Google Drive for desktop mounts (separate from physical Files mount)",
  builder: (y: Argv) => y
    .command(verb("list", c => c.mounts()))
    .command(verb("sources", c => c.sources()))
    .command(verb("mount <source> [path]", (c, a) => c.mount(a.source, a.path, a.label), y => projectsOptions(y).option("label", { type: "string" })))
    .command(verb("unmount <id>", async (c, a) => { await confirmProjects(a, `Remove Drive mount ${a.id} from all its targets? Source files stay in Drive.`); return c.unmount(a.id) }, y => projectsOptions(y).option("yes", { type: "boolean" })))
    .command(verb("files <id>", (c, a) => c.files(a.id, a.offset, a.limit), y => projectsOptions(y).option("offset", { type: "number", default: 0 }).option("limit", { type: "number", default: 200 })))
    .command(verb("search <id> <query>", (c, a) => c.search(a.id, a.query)))
    .command(verb("read <id> <file>", (c, a) => c.read(a.id, a.file)))
    .command(verb("sync [id]", async () => { throw new FilesError("unavailable", 501, "This runtime indexes mounts automatically. Its /api/v1/drive API has no manual sync endpoint; list shows status and last_sync_at.") }))
    .command(cmd({ command: "citation <ref>", builder: projectsOptions, handler: (a: any) => run(a, () => readDriveCitation(a.ref, openCitationProjects)) }))
    .demandCommand(1),
  handler: () => {},
})
