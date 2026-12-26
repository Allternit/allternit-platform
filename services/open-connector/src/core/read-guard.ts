import { AsyncLocalStorage } from "node:async_hooks";
import { readGuardRefusedServices } from "./read-guard-refused.ts";

/**
 * Write guard behind the MCP `read_action` tool.
 *
 * `read_action` runs the same provider executor as `execute_action`, but every
 * outbound HTTP request made while it runs must be GET, HEAD or OPTIONS. Any
 * other method is refused before the request is sent. The guard holds by
 * construction; action names can only refuse more, never allow more:
 *
 * - `context.fetcher` is replaced with a guarded fetcher for the run;
 * - `globalThis.fetch` is wrapped once, and the wrapper refuses writes while an
 *   AsyncLocalStorage read scope is active. Code outside a read scope (for
 *   example a concurrent `execute_action`) passes straight through;
 * - actions named after a change (`delete_bookmark`, `create_invoice`) are refused
 *   up front, because some services make changes through GET;
 * - providers that can send through a transport the guard cannot see (raw
 *   sockets, SMTP/IMAP, SDKs with their own HTTP stack, MCP clients) are refused
 *   up front, from the generated list in `read-guard-refused.ts`.
 */

const readMethods = new Set(["GET", "HEAD", "OPTIONS"]);
const methodOverrideHeaders = ["x-http-method-override", "x-http-method", "x-method-override"];
const guardMarker = Symbol.for("open-connector.read-guard.fetch");

/** First words of action names that say the action changes something. */
const writeVerbs = new Set(
  (
    "accept activate add approve archive assign attach block book buy cancel clear close complete create deactivate " +
    "decline delete detach disable edit enable forward invite mark merge move patch pay pause publish purchase purge " +
    "refund reject remove rename replace reply reset restart restore resume revoke schedule send set start stop submit " +
    "subscribe transfer trigger unarchive unsubscribe update upload upsert void"
  ).split(" "),
);

interface ReadGuardScope {
  /** Refusals recorded during the run, even if the executor swallowed the error. */
  refusals: string[];
}

const readScope = new AsyncLocalStorage<ReadGuardScope>();

/** Calls whatever `globalThis.fetch` is at call time (the guarded wrapper once installed). */
const callGlobalFetch = ((input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]) =>
  globalThis.fetch(input, init)) as typeof fetch;

/**
 * Error thrown by the guard instead of sending a non-read request.
 */
export class ReadGuardError extends Error {
  readonly code = "read_only_refused";

  constructor(message: string) {
    super(message);
    this.name = "ReadGuardError";
  }
}

/**
 * Return true when a provider service may never run under `read_action`.
 */
export function isReadGuardRefusedService(service: string): boolean {
  return readGuardRefusedServices.has(service);
}

/**
 * Return true when an action's own name (`service.verb_object`) says it changes
 * something. Such an action never runs under `read_action`, even if it only
 * sends GET requests.
 */
export function isWriteNamedAction(actionId: string): boolean {
  const name = actionId.slice(actionId.indexOf(".") + 1);
  return writeVerbs.has(name.split("_")[0].toLowerCase());
}

/**
 * Wrap a fetch function so it refuses every request that is not GET, HEAD or
 * OPTIONS. The check runs before the wrapped fetch is called, so a refused
 * request never leaves the process. Defaults to the global fetch.
 */
export function createReadGuardedFetcher(fetcher: typeof fetch = callGlobalFetch): typeof fetch {
  const guarded = (input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]) => {
    const refusal = describeRefusal(input, init);
    if (refusal) {
      readScope.getStore()?.refusals.push(refusal);
      return Promise.reject(new ReadGuardError(refusal));
    }
    return fetcher(input, init);
  };
  return guarded as typeof fetch;
}

/**
 * Run `body` inside a read scope. Every `globalThis.fetch` call made from it,
 * including calls from timers and promises it starts, is held to read methods.
 * Returns the body's result plus every refusal the guard made.
 */
export async function runReadGuarded<T>(body: () => Promise<T>): Promise<{ result: T; refusals: string[] }> {
  ensureGlobalFetchGuard();
  const scope: ReadGuardScope = { refusals: [] };
  const result = await readScope.run(scope, body);
  return { result, refusals: scope.refusals };
}

/**
 * Run `body` outside any read scope. Used only for the runtime's own credential
 * resolution, so an expired OAuth token can still be refreshed (a POST to the
 * token endpoint) before a read. Provider executor code never runs here.
 */
export function outsideReadScope<T>(body: () => T): T {
  return readScope.exit(body);
}

/**
 * Install the read-scope check on `globalThis.fetch` once. If something has
 * since replaced `globalThis.fetch` (a test stub, another wrapper), the new
 * function is wrapped too, so the guard never silently drops out.
 */
export function ensureGlobalFetchGuard(): void {
  const current = globalThis.fetch as typeof fetch & { [guardMarker]?: true };
  if (current[guardMarker]) {
    return;
  }

  const wrapper = ((input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]) => {
    const scope = readScope.getStore();
    if (scope) {
      const refusal = describeRefusal(input, init);
      if (refusal) {
        scope.refusals.push(refusal);
        return Promise.reject(new ReadGuardError(refusal));
      }
    }
    return current(input, init);
  }) as typeof fetch & { [guardMarker]?: true };
  wrapper[guardMarker] = true;
  globalThis.fetch = wrapper;
}

function describeRefusal(input: Parameters<typeof fetch>[0], init: Parameters<typeof fetch>[1]): string | undefined {
  const method = methodOverride(input, init) ?? requestMethod(input, init);
  if (readMethods.has(method)) {
    return undefined;
  }
  return `read_action refuses ${method} ${requestHost(input)}: this action writes; use execute_action through an approval`;
}

/** A GET that carries a method-override header is treated as the method it names. */
function methodOverride(input: Parameters<typeof fetch>[0], init: Parameters<typeof fetch>[1]): string | undefined {
  let headers: Headers;
  try {
    headers = new Headers(
      init?.headers ?? (typeof input === "object" && input !== null && "headers" in input ? input.headers : undefined),
    );
  } catch {
    return "UNREADABLE-HEADERS";
  }
  for (const name of methodOverrideHeaders) {
    const value = headers.get(name);
    if (value) {
      return value.trim().toUpperCase();
    }
  }
  return undefined;
}

function requestMethod(input: Parameters<typeof fetch>[0], init: Parameters<typeof fetch>[1]): string {
  if (typeof init?.method === "string") {
    return init.method.toUpperCase();
  }
  if (typeof input === "object" && input !== null && "method" in input && typeof input.method === "string") {
    return input.method.toUpperCase();
  }
  return "GET";
}

function requestHost(input: Parameters<typeof fetch>[0]): string {
  try {
    const raw = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    return new URL(raw).host || "unknown host";
  } catch {
    return "unknown host";
  }
}
