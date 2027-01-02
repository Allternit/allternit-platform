/**
 * `gizzi company` — the company set up in Office on the web or phone: show it, its teams, renewals and
 * brain, ask the brain, add a rule or a renewal, give a team's bot a job, and see bot seat rules or set
 * one to ask first. Logic in cli/work/company.ts.
 *
 * Teams of the person's own: add, change, remove, export, import and make them. Logic in cli/work/company-own.ts.
 */
import fs from "node:fs/promises"
import path from "node:path"
import * as prompts from "@clack/prompts"
import type { Argv } from "yargs"
import { cmd } from "@/cli/commands/cmd"
import * as company from "@/cli/work/company"
import * as own from "@/cli/work/company-own"
import { liveDeps } from "@/cli/work/company-live"

type Args = { json?: boolean; org?: string }

/** In one write each, because separate `UI.println` writes are not waited for and can arrive in another order. */
const print = (lines: string[]) => process.stderr.write(`${lines.join("\n")}\n`)

async function show(args: Args, then: (deps: company.Deps) => Promise<own.Asked>): Promise<own.Asked> {
  let out: own.Asked
  try {
    // Progress goes to stderr, so --json stays one object on stdout.
    out = await then(await liveDeps({ org: args.org, say: (line) => print([line]) }))
  } catch (e) {
    const error = company.plainError(e)
    out = { ok: false, lines: company.wrap(error), json: { ok: false, error } }
  }
  if (args.json) console.log(JSON.stringify(out.json))
  else print(out.lines)
  if (!out.ok) process.exitCode = 1
  return out
}

async function run(args: Args, then: (deps: company.Deps) => Promise<company.Output>): Promise<void> {
  await show(args, then)
}

/** Shows what would happen first. A person at a terminal can then say yes; a script has to pass the answer itself. */
async function runAsked(
  args: Args,
  answer: string | undefined,
  question: string,
  then: (deps: company.Deps, answer?: string) => Promise<own.Asked>,
): Promise<void> {
  const out = await show(args, (deps) => then(deps, answer))
  if (!out.next || !out.ok || args.json || !process.stdin.isTTY || !process.stdout.isTTY) return
  const yes = await prompts.confirm({ message: question, initialValue: false })
  if (yes === true) await run(args, (deps) => then(deps, out.next))
}

/** A JSON file, with a plain reason when it can't be used. */
async function readJson(file: string): Promise<unknown> {
  let text: string
  try {
    text = await fs.readFile(path.resolve(file), "utf8")
  } catch {
    throw new Error(`${file} could not be opened.`)
  }
  try {
    return JSON.parse(text)
  } catch {
    throw new Error(`${file} is not a JSON file.`)
  }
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
        .option("bot", { type: "string", describe: "a bot of the team by role or name (default: its lead)" }),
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

// ── teams of the person's own ─────────────────────────────────────────────

const TEAM = { type: "string", demandOption: true, describe: "team name or id" } as const
const BOT = { type: "string", demandOption: true, describe: "bot name or id in the team" } as const
/** Each use of the option adds one; it never takes the words after it. */
const each = (describe: string) => ({ type: "string", array: true, nargs: 1, describe }) as const

const teamOptions = <T>(y: Argv<T>) =>
  common(y)
    .option("line", { type: "string", describe: "what the team does, up to 90 characters" })
    .option("goal", { type: "string", describe: "its goal, up to 90 characters" })
    .option("lead", { type: "string", describe: 'the bot that leads it; "" when nobody does' })

const botOptions = <T>(y: Argv<T>) =>
  common(y)
    .option("first", { type: "string", describe: "a first job offered in its chat; it never starts by itself" })
    .option("ask", each("something it always asks you first (repeat, up to 5)"))
    .option("owns", each("a kind of work other bots hand to it (repeat, up to 6)"))
    .option("splits", { type: "boolean", describe: "it splits work, hands it out and checks it" })
    .option("lead", { type: "boolean", describe: "it leads the team" })
    .option("art", { type: "string", describe: "its picture: pack/character" })
    .option("use", { type: "string", describe: "a bot you already have takes this place, as it is" })

const YES = { type: "boolean", default: false, describe: "do it without asking" } as const

const TeamsCommand = cmd({
  command: "teams",
  describe: "Your own and the built-in teams, their bots and rules",
  builder: (y) => common(y),
  handler: (args) => run(args, own.teams),
})

const TeamCommand = cmd({
  command: "team <team>",
  describe: "One team: what each bot does, owns and asks first",
  builder: (y) => common(y.positional("team", TEAM)),
  handler: (args) => run(args, (deps) => own.team(deps, args.team)),
})

const AddTeamCommand = cmd({
  command: "add-team <name..>",
  describe: "Add a team of your own (makes no bot yet)",
  builder: (y) =>
    teamOptions(y.positional("name", { type: "string", array: true, demandOption: true })).option("bot", {
      ...each('a bot of the team, as "Name: what it does" (repeat, 1 to 12)'),
      demandOption: true,
    }),
  handler: (args) =>
    run(args, (deps) =>
      own.addTeam(deps, { name: args.name.join(" "), line: args.line, goal: args.goal, lead: args.lead, bots: args.bot }),
    ),
})

const EditTeamCommand = cmd({
  command: "edit-team <team>",
  describe: 'Change a team of your own ("" clears a field; no options sends it to its bots again)',
  builder: (y) => teamOptions(y.positional("team", TEAM)).option("name", { type: "string", describe: "a new name" }),
  handler: (args) =>
    run(args, (deps) => own.editTeam(deps, args.team, { name: args.name, line: args.line, goal: args.goal, lead: args.lead })),
})

const RemoveTeamCommand = cmd({
  command: "remove-team <team>",
  describe: "Remove a team of your own (its bots stay in your account)",
  builder: (y) => common(y.positional("team", TEAM)).option("yes", YES),
  handler: (args) =>
    runAsked(args, args.yes ? "yes" : undefined, "Remove this team?", (deps, yes) => own.removeTeam(deps, args.team, yes)),
})

const AddBotCommand = cmd({
  command: "add-bot <team> <name>",
  describe: "Add a bot to a team of your own (does not make it yet)",
  builder: (y) =>
    botOptions(y.positional("team", TEAM).positional("name", { type: "string", demandOption: true })).option("job", {
      type: "string",
      demandOption: true,
      describe: "what it does, up to 240 characters",
    }),
  handler: (args) =>
    run(args, (deps) =>
      own.addBot(deps, args.team, { name: args.name, job: args.job, first: args.first, ask: args.ask, owns: args.owns, splits: args.splits, lead: args.lead, art: args.art, use: args.use }),
    ),
})

const EditBotCommand = cmd({
  command: "edit-bot <team> <bot>",
  describe: 'Change a bot of a team of your own ("" clears a field)',
  builder: (y) =>
    botOptions(y.positional("team", TEAM).positional("bot", BOT))
      .option("name", { type: "string", describe: "a new name" })
      .option("job", { type: "string", describe: "what it does, up to 240 characters" }),
  handler: (args) =>
    run(args, (deps) =>
      own.editBot(deps, args.team, args.bot, { name: args.name, job: args.job, first: args.first, ask: args.ask, owns: args.owns, splits: args.splits, lead: args.lead, art: args.art, use: args.use }),
    ),
})

const RemoveBotCommand = cmd({
  command: "remove-bot <team> <bot>",
  describe: "Take a bot out of a team of your own (it stays in your account)",
  builder: (y) => common(y.positional("team", TEAM).positional("bot", BOT)).option("yes", YES),
  handler: (args) =>
    runAsked(args, args.yes ? "yes" : undefined, "Take this bot out of the team?", (deps, yes) =>
      own.removeBot(deps, args.team, args.bot, yes),
    ),
})

const turnCommand = (on: boolean) =>
  cmd({
    command: `turn-${on ? "on" : "off"} <team> [bot]`,
    describe: on ? "Put a team, or one bot of it, in your company" : "Leave a team, or one bot of it, out (made bots stay in your account)",
    builder: (y) => common(y.positional("team", TEAM).positional("bot", { ...BOT, demandOption: false })),
    handler: (args) => run(args, (deps) => own.turn(deps, args.team, args.bot, on)),
  })

const ChooseCommand = cmd({
  command: "choose <team> <bot>",
  describe: "Say what to do about a name you already have (without --use or --new it forgets the answer)",
  builder: (y) =>
    common(y.positional("team", TEAM).positional("bot", BOT))
      .option("use", { type: "string", describe: "your bot that takes the place: id, name or @handle" })
      .option("new", { type: "boolean", describe: "make a new bot" })
      .conflicts("use", "new"),
  handler: (args) => run(args, (deps) => own.choose(deps, args.team, args.bot, { use: args.use, fresh: args.new })),
})

const AddJobCommand = cmd({
  command: "add-job <team> <bot>",
  describe: "Put the job of its place in the instructions of a bot you already had",
  builder: (y) => common(y.positional("team", TEAM).positional("bot", BOT)),
  handler: (args) => run(args, (deps) => own.addJob(deps, args.team, args.bot)),
})

const CreateCommand = cmd({
  command: "create [team]",
  describe: "Make the bots: shows every team and bot first, and makes them only after your yes",
  builder: (y) =>
    common(y.positional("team", { ...TEAM, demandOption: false, describe: "only this team (default: the whole company)" })).option("confirm", {
      type: "string",
      describe: "the code shown with the list, to make exactly that list",
    }),
  handler: (args) =>
    runAsked(args, args.confirm, "Make these?", (deps, code) => own.create(deps, args.team, code)),
})

const ExportCommand = cmd({
  command: "export [file]",
  describe: "Write your own teams to a file, or print them",
  builder: (y) =>
    common(y.positional("file", { type: "string" })).option("team", { type: "string", describe: "only this team" }),
  handler: async (args) => {
    if (args.file === undefined) return run({ ...args, json: true }, (deps) => own.exportTeams(deps, args.team))
    const file = path.resolve(args.file)
    return run(args, async (deps) => {
      const out = await own.exportTeams(deps, args.team)
      if (!out.ok) return out
      try {
        await fs.writeFile(file, `${JSON.stringify(out.json, null, 2)}\n`, { mode: 0o600, flag: "wx" })
      } catch (e) {
        const why = (e as NodeJS.ErrnoException).code === "EEXIST" ? "is there already. Pick another name." : "could not be written."
        throw new Error(`${file} ${why}`)
      }
      return { ok: true, lines: [...out.lines, `Saved in ${file}`], json: { ok: true, file, teams: out.json.teams.length } }
    })
  },
})

const ImportCommand = cmd({
  command: "import <file>",
  describe: "Add teams from a file as a draft: shows what would happen, and saves only with --apply",
  builder: (y) =>
    common(y.positional("file", { type: "string", demandOption: true }))
      .option("apply", { type: "boolean", default: false, describe: "back up your company and save the teams" })
      .option("replace", { type: "boolean", default: false, describe: "let the file's teams replace yours of the same name" }),
  handler: (args) =>
    run(args, async (deps) =>
      own.importTeams(deps, await readJson(args.file), {
        apply: args.apply,
        replace: args.replace,
        again: `gizzi company import ${JSON.stringify(args.file)}`,
      }),
    ),
})

const RestoreCommand = cmd({
  command: "restore <file>",
  describe: "Put your company back to a backup an import made",
  builder: (y) => common(y.positional("file", { type: "string", demandOption: true })).option("yes", YES),
  handler: (args) =>
    runAsked(args, args.yes ? "yes" : undefined, "Put it back?", async (deps, yes) =>
      own.restore(deps, await readJson(args.file), yes, `gizzi company restore ${JSON.stringify(args.file)}`),
    ),
})

export const CompanyCommand = cmd({
  command: "company",
  describe: "your company from Office: teams of your own, bots, renewals, brain, rules, seats and jobs",
  builder: (yargs: Argv) =>
    yargs
      .command(viewCommand(["$0", "show"], "show", "Show the company"))
      .command(TeamsCommand)
      .command(TeamCommand)
      .command(AddTeamCommand)
      .command(EditTeamCommand)
      .command(RemoveTeamCommand)
      .command(AddBotCommand)
      .command(EditBotCommand)
      .command(RemoveBotCommand)
      .command(turnCommand(true))
      .command(turnCommand(false))
      .command(ChooseCommand)
      .command(CreateCommand)
      .command(AddJobCommand)
      .command(ExportCommand)
      .command(ImportCommand)
      .command(RestoreCommand)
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
