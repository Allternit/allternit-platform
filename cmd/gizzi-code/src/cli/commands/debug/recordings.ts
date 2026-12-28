/**
 * `gizzi debug recordings`: checks on saved browser recordings (Teach), against the computer-use
 * gateway on this computer. They were on the phone's old workflows panel.
 *
 *   gizzi debug recordings list
 *   gizzi debug recordings self-check              record, teach, replay and check a built-in page
 *   gizzi debug recordings verify <id> --url <u>   replay a recording on a page and compare
 *   gizzi debug recordings receipt <check>         whether a check's receipt was changed since
 */
import { createInterface } from "node:readline/promises"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { visible } from "@/runtime/services/api/automation-review"

const GATEWAY = (process.env.ALLTERNIT_ACU_URL || "http://127.0.0.1:8760").replace(/\/+$/, "")
const BASE = "/v1/browser-skills"
const POLL_MS = 1_500
const LIMIT_MS = 5 * 60_000

async function gateway<T>(path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${GATEWAY}${BASE}${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: { Accept: "application/json", ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(30_000),
  }).catch(() => {
    throw new Error("The recorder on this computer isn't running. Open Allternit Desktop and try again.")
  })
  const text = await response.text()
  if (!response.ok) {
    let why = text
    try {
      const said = JSON.parse(text)
      why = typeof said.detail === "string" ? said.detail : (said.message ?? said.error ?? text)
    } catch {}
    throw new Error(visible(String(why || `The recorder answered ${response.status}.`)))
  }
  return JSON.parse(text) as T
}

interface Check {
  verify_id: string
  status: string
  network?: { status: string; deviations: unknown[] }
  receipt_hash?: string
  error?: string | null
}

async function check(body: Record<string, unknown>, asJson: boolean): Promise<number> {
  const started = await gateway<{ verify_id: string }>("/verify", body)
  const until = Date.now() + LIMIT_MS
  let result: Check
  for (;;) {
    result = await gateway<Check>(`/verify/${encodeURIComponent(started.verify_id)}`)
    if (!["queued", "pending", "running", "started"].includes(result.status)) break
    if (Date.now() > until) throw new Error(`Still running after 5 minutes: ${started.verify_id}`)
    await new Promise((r) => setTimeout(r, POLL_MS))
  }
  if (asJson) console.log(JSON.stringify(result, null, 2))
  else {
    console.log(`${result.verify_id}: ${visible(result.status)}`)
    if (result.network) console.log(`Requests: ${visible(result.network.status)}, ${result.network.deviations.length} different`)
    if (result.receipt_hash) console.log(`Receipt: ${visible(result.receipt_hash)}`)
    if (result.error) console.error(visible(result.error))
  }
  return result.error || /fail|error/i.test(result.status) || result.network?.deviations.length ? 1 : 0
}

/** A replay does every step for real, also ones that send or buy. A person says yes to that at their own terminal. */
async function agreed(id: string, url: string): Promise<boolean> {
  if (!process.stdin.isTTY || !process.stdout.isTTY) throw new Error("A replay does every step for real, so it needs your yes. Run this in your own terminal.")
  const ask = createInterface({ input: process.stdin, output: process.stdout })
  try {
    const answer = await ask.question(visible(`Replay ${id} on ${url}? Every step is done for real, including any that send, buy or delete. Type yes: `))
    return answer.trim().toLowerCase() === "yes"
  } finally {
    ask.close()
  }
}

function verb(work: (argv: any) => Promise<number>) {
  return async (argv: any) => {
    try {
      process.exitCode = await work(argv)
    } catch (e) {
      console.error(e instanceof Error ? e.message : String(e))
      process.exitCode = 1
    }
  }
}

const json = (y: Argv) => y.option("json", { type: "boolean", default: false, describe: "one JSON document on stdout" })

export const RecordingsCommand = cmd({
  command: "recordings",
  describe: "check saved recordings: self-check, verify, receipt",
  builder: (yargs: Argv) =>
    yargs
      .command({
        command: ["list", "$0"],
        describe: "saved recordings",
        builder: json,
        handler: verb(async (argv) => {
          const { specs = [] } = await gateway<{ specs?: Array<{ skill_id: string; title?: string; valid: boolean; error: string | null }> }>("")
          if (argv.json) console.log(JSON.stringify(specs, null, 2))
          else if (!specs.length) console.log("No recordings on this computer.")
          else for (const s of specs) console.log(visible(`${s.skill_id}  ${s.title ?? ""}${s.valid ? "" : ` (can't be used: ${s.error ?? "not valid"})`}`))
          return 0
        }),
      })
      .command({
        command: "self-check",
        describe: "record, teach, replay and check a built-in page",
        builder: json,
        handler: verb((argv) => check({}, !!argv.json)),
      })
      .command({
        command: "verify <id>",
        describe: "replay a recording on a page and compare what it asked for",
        builder: (y: Argv) =>
          json(y)
            .positional("id", { type: "string", demandOption: true, describe: "the recording's id" })
            .option("url", { type: "string", demandOption: true, describe: "the page, http(s)://…" }),
        handler: verb(async (argv) => {
          if (!/^https?:\/\//i.test(String(argv.url))) throw new Error("--url needs a whole address, like http://127.0.0.1:8080/form")
          if (!(await agreed(String(argv.id), String(argv.url)))) {
            console.error("Nothing was replayed.")
            return 1
          }
          return check({ skill_id: String(argv.id), target_url: String(argv.url) }, !!argv.json)
        }),
      })
      .command({
        command: "receipt <check>",
        describe: "whether a check's receipt was changed since",
        builder: (y: Argv) => json(y).positional("check", { type: "string", demandOption: true, describe: "the check's id" }),
        handler: verb(async (argv) => {
          const r = await gateway<{ valid: boolean; tampered: boolean }>(`/verify/${encodeURIComponent(String(argv.check))}/receipt/check`)
          if (argv.json) console.log(JSON.stringify(r, null, 2))
          else console.log(r.valid && !r.tampered ? "The receipt is unchanged." : "The receipt was changed.")
          return r.valid && !r.tampered ? 0 : 1
        }),
      }),
  handler: () => {},
})
