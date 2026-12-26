/**
 * `gizzi company` — the company set up in Office on the web or phone: show it, its teams, renewals and
 * brain, ask the brain, add a rule or a renewal, give a team's bot a job, and see bot seat rules or set
 * one to ask first. Logic in cli/work/company.ts.
 */
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import { UI } from "@/cli/ui"
import * as company from "@/cli/work/company"
import { liveDeps } from "@/cli/work/company-live"

type Args = { json?: boolean; org?: string }

async function run(args: Args, then: (deps: company.Deps) => Promise<company.Output>): Promise<void> {
  let out: company.Output
  try {
    // Progress goes to stderr, so --json stays one object on stdout.
    out = await then(await liveDeps({ org: args.org, say: (line) => UI.println(line) }))
  } catch (e) {
    const error = company.plainError(e)
    out = { ok: false, lines: company.wrap(error), json: { ok: false, error } }
  }
  if (args.json) console.log(JSON.stringify(out.json))
  else for (const line of out.lines) UI.println(line)
  if (!out.ok) process.exitCode = 1
}

const common = <T>(y: Argv<T>) =>
  y
    .option("json", { type: "boolean", default: false, describe: "print the result as JSON" })
    .option("org", { type: "string", describe: "another workspace: an organization id, or personal" })

const viewCommand = (command: string | string[], what: company.View, describe: string) =>
  cmd({
    command,
    describe,
    builder: (y) => common(y),
    handler: (args) => run(args, (deps) => company.view(deps, what)),
  })

const AskCommand = cmd({
  command: "ask <question..>",
  describe: "Answer a question from the company brain's saved facts",
  builder: (y) => common(y.positional("question", { type: "string", array: true, demandOption: true })),
  handler: (args) => run(args, (deps) => company.ask(deps, args.question.join(" "))),
})

const AddRuleCommand = cmd({
  command: "add-rule <team> <rule..>",
  describe: "Add a rule to a team",
  builder: (y) =>
    common(
      y
        .positional("team", { type: "string", demandOption: true, describe: "team name or id" })
        .positional("rule", { type: "string", array: true, demandOption: true }),
    ),
  handler: (args) => run(args, (deps) => company.addRule(deps, args.team, args.rule.join(" "))),
})

const AddRenewalCommand = cmd({
  command: "add-renewal <name..>",
  describe: "Add something the company pays for",
  builder: (y) =>
    common(
      y
        .positional("name", { type: "string", array: true, demandOption: true })
        .option("day", { type: "number", demandOption: true, describe: "day of the month, 1 to 31" })
        .option("amount", { type: "number", demandOption: true, describe: "what it costs each time, in dollars" })
        .option("yearly", { type: "boolean", default: false, describe: "once a year, not monthly" })
        .option("month", { type: "number", describe: "month of a yearly one, 1 to 12 (default: this month)" }),
    ),
  handler: (args) =>
    run(args, (deps) =>
      company.addRenewal(deps, {
        name: args.name.join(" "),
        day: args.day,
        amount: args.amount,
        yearly: args.yearly,
        month: args.month,
      }),
    ),
})

const JobCommand = cmd({
  command: "job <team> <job..>",
  describe: "Give a team's bot a job and wait for its reply",
  builder: (y) =>
    common(
      y
        .positional("team", { type: "string", demandOption: true, describe: "team name or id" })
        .positional("job", { type: "string", array: true, demandOption: true })
        .option("bot", { type: "string", describe: "a bot of the team by role (default: its lead)" }),
    ),
  handler: (args) => run(args, (deps) => company.giveJob(deps, args.team, args.job.join(" "), args.bot)),
})

const SeatsCommand = cmd({
  command: "seats",
  describe: "Bot seats, their rules and whether this computer holds them",
  builder: (y) => common(y),
  handler: (args) => run(args, (deps) => company.seats(deps)),
})

const SetSeatRuleCommand = cmd({
  command: "set-seat-rule <seat> <rule..>",
  describe: "Set a bot seat to ask first (limits and On its own are set in the app)",
  builder: (y) =>
    common(
      y
        .positional("seat", { type: "string", demandOption: true, describe: "seat id, title or bot name" })
        .positional("rule", { type: "string", array: true, demandOption: true, describe: "ask" }),
    ),
  handler: (args) => run(args, (deps) => company.setSeatRule(deps, args.seat, args.rule.join(" "))),
})

export const CompanyCommand = cmd({
  command: "company",
  describe: "your company from Office: teams, renewals, brain, rules, seats and jobs",
  builder: (yargs: Argv) =>
    yargs
      .command(viewCommand(["$0", "show"], "show", "Show the company"))
      .command(viewCommand("teams", "teams", "Teams, their leads and rules"))
      .command(viewCommand("renewals", "renewals", "What the company pays for, and when"))
      .command(viewCommand("brain", "brain", "The company brain's saved facts"))
      .command(AskCommand)
      .command(AddRuleCommand)
      .command(AddRenewalCommand)
      .command(JobCommand)
      .command(SeatsCommand)
      .command(SetSeatRuleCommand),
  async handler() {},
})
