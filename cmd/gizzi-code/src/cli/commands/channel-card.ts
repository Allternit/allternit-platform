/**
 * `gizzi channel-card render --provider <slack|teams|discord|telegram|whatsapp>`
 *
 * stdin : { envelope, state?, interaction? }   (ChannelCardRenderInput)
 * stdout: { output, text, actionMap, charts, forms, state, langSource }
 * Non-zero exit with `{"error": "..."}` on stdout when the input is bad. allternit-api spawns this
 * once per render and falls back to the text card on a non-zero exit.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { CHANNEL_PROVIDERS, parseAnswerEnvelope, type ChannelProvider } from "@/runtime/integrations/artifacts/answer-contract"
import { renderChannelCard } from "@/runtime/integrations/channel-cards/render"

async function readStdin(): Promise<string> {
  const chunks: Buffer[] = []
  for await (const c of process.stdin) chunks.push(Buffer.from(c))
  return Buffer.concat(chunks).toString("utf8")
}

async function run(provider: string): Promise<number> {
  process.env.DO_NOT_TRACK = "1"
  const fail = (error: string) => {
    process.stdout.write(JSON.stringify({ error }) + "\n")
    return 1
  }
  if (!CHANNEL_PROVIDERS.includes(provider as ChannelProvider)) return fail(`unknown provider: ${provider}`)
  let input: any
  try {
    input = JSON.parse(await readStdin())
  } catch {
    return fail("stdin is not valid JSON")
  }
  if (!input || typeof input !== "object" || !input.envelope) return fail("missing envelope")
  const parsed = parseAnswerEnvelope(JSON.stringify(input.envelope))
  if (!parsed.answer) return fail(`invalid envelope: ${parsed.problems.join("; ")}`)
  try {
    const out = await renderChannelCard(provider as ChannelProvider, { ...input, envelope: parsed.answer })
    process.stdout.write(JSON.stringify(out) + "\n")
    return 0
  } catch (e) {
    return fail(e instanceof Error ? e.message : String(e))
  }
}

export const ChannelCardCommand = cmd({
  command: "channel-card",
  describe: "Compile an answer card for a messaging channel (used by allternit-api)",
  builder: (yargs: Argv) =>
    yargs.command({
      command: "render",
      describe: "stdin JSON {envelope,state?,interaction?} -> stdout JSON",
      builder: (y: Argv) => y.option("provider", { type: "string", demandOption: true, choices: [...CHANNEL_PROVIDERS] }),
      handler: async (argv: any) => {
        process.exitCode = await run(String(argv.provider))
      },
    }),
  handler: () => {},
})
