import { ProjectsClient, readDriveCitation, openCitationProjects } from "@/cli/projects/client"
import { sessionRuntimeCall } from "@/cli/projects/session-api"
import { filesDriveEnabled, FILES_DRIVE_OFF } from "@/cli/files/flag"
import { getLiveSession } from "../../services/liveSession"
export const wantsDriveInContext = (args?: string) => /^drive(?:\s|$)/i.test(args?.trim() ?? "")
export async function driveInContext(args: string): Promise<string> {
  try {
    if (!(await filesDriveEnabled())) return FILES_DRIVE_OFF
    const [, action = "list", id] = args.trim().split(/\s+/)
    if (action === "citation" && id) {
      const text = await readDriveCitation(id, openCitationProjects)
      return `${text.name}${text.truncated ? " (bounded text)" : ""}\n${text.text}`
    }
    if (!["list", "add", "remove"].includes(action) || (action !== "list" && !id))
      return "Usage: /context drive list | add <mount-id> | remove <mount-id> | citation <file:gdrive:…>"
    // The terminal transcript UUID is not the canonical stored engine session ID.
    const sessionID = getLiveSession().sessionID
    if (!sessionID) return "Drive context unavailable: no current stored engine session. Sign in and use /new to start a separate owned session. Existing history stays in its current session."
    const client = new ProjectsClient(sessionRuntimeCall())
    const result = await client.context(sessionID, action as "list" | "add" | "remove", id)
    return JSON.stringify(result, null, 2) + (action === "remove" ? "\nRemoved only this session's explicit target. Other targets and inherited project/bot access stay in place." : "")
  } catch (error) {
    return `Drive context unavailable: ${(error as Error).message}. Old or unowned sessions cannot be claimed here. After signing in, /new starts a separate owned session; it does not move existing history.`
  }
}
