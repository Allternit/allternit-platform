/**
 * A bot's own keys for the turn now running (`PromptInput.toolSecrets`).
 *
 * allternit-api looks the keys up after checking that the signed-in person owns
 * the bot, keeps only what the Vault access rules allow for this turn, and sends
 * them beside the message. They reach the bash tool's child process as environment
 * variables and nothing else: they are never put in `metadata`, `system` or the
 * `bot` marker (all stored on the user message), never written to disk and never
 * logged.
 *
 * The keys the rules hold back come as names with a state (`PromptInput.heldSecrets`).
 * The owner is asked only when a command names one: the command does not run, the
 * approval opens, and the key arrives on the next turn after a yes.
 *
 * The variables end with the turn. The mask outlives it: SecretRedactor hides
 * the values in every stored part, model-bound tool result and bus event until
 * the session is removed, so a value a command wrote to a file stays hidden
 * when a later turn reads that file.
 *
 * Free of Session imports so Session.remove can dispose it without a cycle.
 */
import { platformRequest } from "@/runtime/bots/platform-api"
import { SecretRedactor } from "@/runtime/session/environment/redactor"

export namespace BotToolSecrets {
  /** Server states (`HeldKey` in allternit-api's vault_items.rs), plus "allowed": the owner allowed it during this turn. */
  type State = "ask" | "waiting" | "refused" | "other_chat" | "no_rule" | "unavailable" | "allowed"
  type Turn = {
    env: Record<string, string>
    /** Keys this turn does not have, by name. */
    held: Map<string, State>
    agentId: string
    /** The chat id allternit-api knows this turn by; the owner's yes is tied to it. */
    chatId: string
    /** Written once, so a state that changes mid-turn doesn't rewrite the cached system text. */
    prompt: string
  }

  const turns = new Map<string, Turn>()

  const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/
  /** Names that would change how a command runs instead of handing it a key. */
  const RESERVED =
    /^(PATH|HOME|SHELL|USER|IFS|ENV|BASH_ENV|SHELLOPTS|BASHOPTS|PS4|PROMPT_COMMAND|NODE_OPTIONS|NODE_PATH|PERL5OPT|PERL5LIB|RUBYOPT|RUBYLIB|PYTHON(PATH|HOME|STARTUP)|GIT_SSH(_COMMAND)?|GIT_EXEC_PATH|SSL_CERT_(FILE|DIR)|NODE_EXTRA_CA_CERTS|(HTTPS?|ALL|NO)_PROXY|LD_.*|DYLD_.*|GIZZI_.*|ALLTERNIT_GUIDANCE_.*)$/i

  /** The redactor's own key, so a cloud environment's secrets in the same session are kept apart. */
  const maskKey = (sessionID: string) => `${sessionID}#bot-tool-secrets`

  function parse(raw: unknown): Record<string, string> {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {}
    return Object.fromEntries(
      Object.entries(raw as Record<string, unknown>).filter(
        (entry): entry is [string, string] =>
          typeof entry[1] === "string" && entry[1].length > 0 && NAME.test(entry[0]) && !RESERVED.test(entry[0]),
      ),
    )
  }

  /** Hold the keys for one turn, and the names of those it doesn't get. Call the returned function when it ends. */
  export function register(sessionID: string, raw: unknown, heldRaw?: unknown): () => void {
    const env = parse(raw)
    const names = (heldRaw ?? {}) as { agentId?: unknown; sessionId?: unknown; keys?: unknown }
    const held = new Map(Object.entries(parse(names.keys)) as [string, State][])
    if (Object.keys(env).length === 0 && held.size === 0) return () => {}
    const mine: Turn = {
      env,
      held,
      agentId: String(names.agentId ?? ""),
      chatId: String(names.sessionId ?? ""),
      prompt: describe(env, held),
    }
    turns.set(sessionID, mine)
    if (Object.keys(env).length > 0) SecretRedactor.register(maskKey(sessionID), env)
    return () => {
      if (turns.get(sessionID) === mine) turns.delete(sessionID)
    }
  }

  /** The variables a command of this session's running turn gets ({} for everything else). */
  export function env(sessionID: string | undefined): Record<string, string> {
    return (sessionID && turns.get(sessionID)?.env) || {}
  }

  const IN_PROMPT: Record<State, string> = {
    ask: "ask first. Name it in a command and the owner is asked",
    waiting: "the owner has been asked and has not answered",
    refused: "the owner said no. Do not ask again today",
    other_chat: "the owner said yes for another chat with you",
    no_rule: "the owner must choose a rule for it in Vault first",
    unavailable: "could not be checked this turn",
    allowed: "allowed now. It arrives on your next turn",
  }

  /** The bot's keys by name and state, for this turn's system text. Never a value. */
  export function prompt(sessionID: string): string | undefined {
    return turns.get(sessionID)?.prompt
  }

  function describe(env: Turn["env"], held: Turn["held"]): string {
    const lines = [
      ...Object.keys(env).map((name) => `- ${name}: ready`),
      ...[...held].map(([name, state]) => `- ${name}: ${IN_PROMPT[state] ?? IN_PROMPT.unavailable}`),
    ]
    return [
      "<bot-keys>",
      "Your keys, by name. You have no others. bash commands get a ready key as an environment variable, and its value is hidden from you.",
      ...lines,
      "If a script reads a key that is not ready, name it in the command (for example KEY=\"$KEY\" ./script). Never ask anyone to paste a key into the chat.",
      "</bot-keys>",
    ].join("\n")
  }

  /** Whether a command reads the variable: `$KEY`, `${KEY}`, `printenv KEY`, `process.env.KEY`, `os.environ["KEY"]`, `$env:KEY`. */
  function reads(command: string, name: string) {
    return new RegExp(
      `\\$\\{?[#!]?${name}\\b|%${name}%|\\bprintenv\\b[^\\n;|&]*\\b${name}\\b|(?:\\benviron|\\bgetenv|\\benv|\\bENV)\\b(?:\\.\\w+)?[\\s.:(\\["'\\\\]{1,4}${name}\\b(?!=)`,
    ).test(command)
  }

  /**
   * The answer for a command that reads a held key, or undefined when it may run. Such a command must
   * not run at all: with the variable empty it could do half its work, or call a service signed out.
   */
  export async function refuse(sessionID: string, command: string, signal?: AbortSignal): Promise<string | undefined> {
    const turn = turns.get(sessionID)
    if (!turn) return undefined
    const names = [...turn.held.keys()].filter((name) => reads(command, name))
    if (names.length === 0) return undefined
    const toAsk = names.filter((name) => turn.held.get(name) === "ask")
    const failed = toAsk.length > 0 ? !(await ask(turn, toAsk, signal)) : false
    return [
      "The command did not run. It uses a key you don't have this turn.",
      ...names.map((name) => {
        switch (turn.held.get(name)) {
          case "ask":
            return failed
              ? `${name}: the owner could not be asked. Tell them they can allow it in Vault.`
              : `${name}: could not be checked. Try again on your next turn.`
          case "waiting":
            return toAsk.includes(name)
              ? `${name}: the owner has been asked. It arrives on your next turn in this chat after they say yes.`
              : `${name}: the owner was already asked and has not answered. It arrives on your next turn in this chat after they say yes.`
          case "refused":
            return `${name}: the owner said no. They will not be asked again for a day.`
          case "other_chat":
            return `${name}: the owner said yes for another chat with you. Try again on a later turn.`
          case "no_rule":
            return `${name}: the owner must choose a rule for it in Vault first. They have not been asked.`
          case "allowed":
            return `${name}: allowed now. It arrives on your next turn.`
          default:
            return `${name}: could not be checked. Try again on your next turn.`
        }
      }),
      "Do the work that doesn't need the key, or say what you are waiting for and stop.",
    ].join("\n")
  }

  /** Open the owner's approval for these keys and note each one's new state. False when the server can't be reached. */
  async function ask(turn: Turn, names: string[], signal?: AbortSignal): Promise<boolean> {
    type Reply = { ready?: string[]; needs_rule?: string[]; held?: { key: string; state: State }[] }
    const reply = await platformRequest<Reply>(
      "POST",
      `/api/v1/agents/${encodeURIComponent(turn.agentId)}/secrets/resolve`,
      { refs: names.map((key) => ({ name: key, key })), ask: true, session_id: turn.chatId },
      { signal, timeoutMs: 15_000 },
    ).catch(() => undefined)
    if (!reply) return false
    for (const key of reply.ready ?? []) turn.held.set(key, "allowed")
    for (const key of reply.needs_rule ?? []) turn.held.set(key, "no_rule")
    for (const { key, state } of reply.held ?? []) turn.held.set(key, state)
    return true
  }

  export function dispose(sessionID: string) {
    turns.delete(sessionID)
    SecretRedactor.unregister(maskKey(sessionID))
  }
}
