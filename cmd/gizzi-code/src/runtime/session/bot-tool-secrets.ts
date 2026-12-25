/**
 * A bot's own keys for the turn now running (`PromptInput.toolSecrets`).
 *
 * allternit-api sends none yet: its `BOT_KEY_DELIVERY` switch is off until the
 * Vault access rules exist, so every turn runs without keys.
 *
 * When it does, allternit-api looks the keys up after checking that the signed-in person
 * owns the bot, and sends them beside the message. They reach the bash tool's
 * child process as environment variables and nothing else: they are never put
 * in `metadata`, `system` or the `bot` marker (all stored on the user
 * message), never written to disk and never logged.
 *
 * The variables end with the turn. The mask outlives it: SecretRedactor hides
 * the values in every stored part, model-bound tool result and bus event until
 * the session is removed, so a value a command wrote to a file stays hidden
 * when a later turn reads that file.
 *
 * Free of Session imports so Session.remove can dispose it without a cycle.
 */
import { SecretRedactor } from "@/runtime/session/environment/redactor"

export namespace BotToolSecrets {
  type Held = { env: Record<string, string> }

  const held = new Map<string, Held>()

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

  /** Hold the keys for one turn. Call the returned function when it ends. */
  export function register(sessionID: string, raw: unknown): () => void {
    const env = parse(raw)
    if (Object.keys(env).length === 0) return () => {}
    const mine: Held = { env }
    held.set(sessionID, mine)
    SecretRedactor.register(maskKey(sessionID), env)
    return () => {
      if (held.get(sessionID) === mine) held.delete(sessionID)
    }
  }

  /** The variables a command of this session's running turn gets ({} for everything else). */
  export function env(sessionID: string | undefined): Record<string, string> {
    return (sessionID && held.get(sessionID)?.env) || {}
  }

  export function dispose(sessionID: string) {
    held.delete(sessionID)
    SecretRedactor.unregister(maskKey(sessionID))
  }
}
