# Gizzi Code source guidance

Follow root `AGENTS.md` and the workspace policy. Native HTTP and Ink are separate execution paths; trace both when changing agent behavior. Keep Guidance V1 client compatibility unless an explicit contract change is part of the task.

## Verification and model guidance

- Coding sessions do not build or run suites. Prepare targeted regression coverage and train verification instructions. Do not commit or push without Eoj's request.
- Full/Lean select instruction and tool exposure. Resource, review, spend and permission policy are separate. Retain useful support for measured failures; delegate only when independent work justifies its cost.
- Preserve provider-bound history and fail explicitly on unsupported recovery or transport. Never remove an approval, sandbox, revocation or cancellation check to make Lean work.

## Data and runtime boundaries

- Use the credential store (`src/runtime/context/config/credential-store.ts`); never persist an API key inline. Secure storage fallback needs the existing insecureFallback marker, 0o600 file/0o700 directory and warning. Preserve log redaction.
- Preserve account/agent hard bans, including external communication bans through connectors and MCP. Tool exposure is not authorization.
- Drizzle schemas live in `src/**/*.sql.ts`. Follow the existing per-folder migration layout and update callers when contracts change.
- Cron function executors use the static function registry. Dynamic `import("@/...")` cannot be resolved by the production compiled bundle.
- Production builds and shipping belong to the approved build train, including npm/GitHub/Homebrew/Desktop sidecars.

## References by task

- Vault, cron, brain memory, skills/plugins, tools, mail and credential subsystem pointers: `docs/agent-guide-reference.md`. Read the relevant section rather than loading the whole catalog.
- Agent creation: repository `docs/AGENT_CREATION_CHECKLIST.md`.
- Release and source acceptance: repository `docs/Operations/DESKTOP_RELEASE.md` and `docs/Operations/HARNESS_PROFILE_IMPLEMENTATION.md`.
- Tests: `test/AGENTS.md` describes shared fixtures.
