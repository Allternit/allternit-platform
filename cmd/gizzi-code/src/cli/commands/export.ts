import type { Argv } from "yargs"
import { Session } from "@/runtime/session"
import { cmd } from "@/cli/commands/cmd"
import { bootstrap } from "@/cli/bootstrap"
import { UI } from "@/cli/ui"
import * as prompts from "@clack/prompts"
import { EOL } from "os"
import { SessionTrace } from "@/runtime/session/trace"

export const ExportCommand = cmd({
  command: "export [sessionID]",
  describe: "export session data as JSON",
  builder: (yargs: Argv) => {
    return yargs.option("include-children", { type: "boolean", default: false, describe: "Include descendant sessions for complete usage accounting" }).positional("sessionID", {
      describe: "session id to export",
      type: "string",
    })
  },
  handler: async (args) => {
    await bootstrap(process.cwd(), async () => {
      let sessionID = args.sessionID
      process.stderr.write(`Exporting session: ${sessionID ?? "latest"}\n`)

      if (!sessionID) {
        UI.empty()
        prompts.intro("Export session", {
          output: process.stderr,
        })

        const sessions = []
        for await (const session of Session.list()) {
          sessions.push(session)
        }

        if (sessions.length === 0) {
          prompts.log.error("No sessions found", {
            output: process.stderr,
          })
          prompts.outro("Done", {
            output: process.stderr,
          })
          return
        }

        sessions.sort((a, b) => b.time.updated - a.time.updated)

        const selectedSession = await prompts.autocomplete({
          message: "Select session to export",
          maxItems: 10,
          options: sessions.map((session) => ({
            label: session.title,
            value: session.id,
            hint: `${new Date(session.time.updated).toLocaleString()} • ${session.id.slice(-8)}`,
          })),
          output: process.stderr,
        })

        if (prompts.isCancel(selectedSession)) {
          throw new UI.CancelledError()
        }

        sessionID = selectedSession as string

        prompts.outro("Exporting session...", {
          output: process.stderr,
        })
      }

      try {
        const sessionInfo = await Session.get(sessionID!)
        const messages = await Session.messages({ sessionID: sessionID! })
        const descendants: { info: Awaited<ReturnType<typeof Session.get>>; messages: Awaited<ReturnType<typeof Session.messages>> }[] = []
        let descendantsComplete = true
        if (args["include-children"]) {
          const queue = [sessionID!]
          const seen = new Set(queue)
          while (queue.length) {
            const parent = queue.shift()!
            for (const child of await Session.children(parent)) {
              if (seen.has(child.id)) continue
              if (seen.size >= 1000) { descendantsComplete = false; continue }
              seen.add(child.id)
              queue.push(child.id)
              descendants.push({ info: child, messages: await Session.messages({ sessionID: child.id }) })
            }
          }
        }

        const exportData = {
          info: sessionInfo,
          ...(args["include-children"] ? { descendants, descendantsComplete } : {}),
          messages: messages.map((msg) => ({
            info: msg.info,
            parts: msg.parts,
          })),
          trace: {
            head: SessionTrace.head(sessionID!),
            entries: SessionTrace.list({ sessionID: sessionID!, after: 0, limit: 5_000 }),
          },
        }

        process.stdout.write(JSON.stringify(exportData, null, 2))
        process.stdout.write(EOL)
      } catch (error) {
        UI.error(`Session not found: ${sessionID!}`)
        process.exit(1)
      }
    })
  },
})
