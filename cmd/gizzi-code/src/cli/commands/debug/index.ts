import { cmd } from "@/cli/commands/cmd"
import { DebugCommand as BaseDebugCommand } from "./debug"
import { ModelCommand } from "./model"
import { RecordingsCommand } from "./recordings"

// The base command owns the sibling subcommands; add `debug model` and `debug recordings` on top.
const baseBuilder = BaseDebugCommand.builder as (yargs: any) => any

export const DebugCommand = cmd({
  command: BaseDebugCommand.command as string,
  describe: BaseDebugCommand.describe as string,
  builder: (yargs: any) => baseBuilder(yargs).command(ModelCommand).command(RecordingsCommand),
  handler: async () => {},
})
