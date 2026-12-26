import type { CommandModule } from "yargs"
import { serveStdio } from "@/runtime/live/team-mcp"

/** `gizzi team-mcp`: the stdio MCP server with `list_team`, `send_message`, `check_inbox` and the room tools. */
export const TeamMcpCommand: CommandModule<{}, {}> = {
  command: "team-mcp",
  describe: "MCP server (stdio) with list_team, send_message, check_inbox and agent room tools for any MCP client",
  handler: async () => {
    await serveStdio()
  },
}
