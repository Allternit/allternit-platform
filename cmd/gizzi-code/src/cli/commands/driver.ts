import type { CommandModule } from "yargs"

/** `gizzi driver mcp` (also `allternit-driver mcp`): stdio MCP server that lets another agent drive this computer. */
export const DriverCommand: CommandModule<{}, {}> = {
  command: "driver",
  describe: "let other agents (agy, Claude Code, Codex) use this computer through Allternit",
  builder: (yargs) =>
    yargs
      .command({
        command: "mcp",
        describe: "stdio MCP server with read_ui, act, run_batch, verify and request_human (needs gizzi login)",
        handler: async () => {
          const { serveDriverStdio } = await import("@/runtime/live/driver-mcp")
          await serveDriverStdio()
        },
      })
      .demandCommand(1, "use: gizzi driver mcp"),
  handler: () => {},
}
