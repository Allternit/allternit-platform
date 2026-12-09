/**
 * Add a computer over SSH from the terminal: `gizzi computers add` and the
 * "Add a computer" action in the /computers pane. One code path for both.
 *
 * Every call is a route on the local allternit-api (Desktop's gateway):
 * POST /api/v1/ssh-connections, POST /api/v1/ssh-connections/:id/connect,
 * GET|POST /api/v1/ssh-keys, GET /api/v1/ssh-connections/config-hosts and
 * GET /api/v1/computers/discover. Nothing here pretends a call worked: a
 * missing or gated route comes back as a plain reason.
 *
 * The parse rule and the six vectors are the same as the web (parse-host.ts),
 * iOS and Android (HostParse.kt) add sheets.
 */
import { gateway } from "@/cli/work/api"

// ── Parse (same rule and vectors as the other surfaces) ─────────────────────

export const HOST_PARSE_RE = /^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:@\s]+)(?::(\d+))?$/
export const DEFAULT_SSH_USER = "root"
export const DEFAULT_SSH_PORT = 22

export type ParsedHost = {
  user: string
  /** As typed; a bracketed IPv6 keeps its brackets (`[fe80::1]`). */
  host: string
  port: number
}

export function parseHost(input: string): ParsedHost | null {
  const m = HOST_PARSE_RE.exec(input.trim())
  if (!m) return null
  const port = m[3] ? Number(m[3]) : DEFAULT_SSH_PORT
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null
  return { user: m[1] ?? DEFAULT_SSH_USER, host: m[2], port }
}

export const HOST_PARSE_VECTORS: readonly { input: string; expected: ParsedHost | null }[] = [
  { input: "example.com", expected: { user: "root", host: "example.com", port: 22 } },
  { input: "eoj@10.0.0.5", expected: { user: "eoj", host: "10.0.0.5", port: 22 } },
  { input: "build.local:2222", expected: { user: "root", host: "build.local", port: 2222 } },
  { input: "deploy@box.example.com:2200", expected: { user: "deploy", host: "box.example.com", port: 2200 } },
  { input: "ops@[fe80::1]:2222", expected: { user: "ops", host: "[fe80::1]", port: 2222 } },
  { input: "not a host", expected: null },
  { input: "eoj@", expected: null },
]

/** A clear reason for input that does not parse. */
export function parseHostOrThrow(input: string): ParsedHost {
  const parsed = parseHost(input)
  if (parsed) return parsed
  const port = /:(\d+)$/.exec(input.trim())
  if (port && (Number(port[1]) < 1 || Number(port[1]) > 65535))
    throw new Error(`"${input}": the port must be between 1 and 65535.`)
  throw new Error(`"${input}" is not a host. Use user@host or user@host:port, for example deploy@box.example.com:2200.`)
}

/** The host as the runtime dials it: brackets off an IPv6 literal. */
export function hostForApi(host: string): string {
  return host.startsWith("[") && host.endsWith("]") ? host.slice(1, -1) : host
}

/** `user@host:port` text from parts, omitting the defaults. */
export function formatHost(parts: { user?: string | null; host: string; port?: number | null }): string {
  const host = parts.host.includes(":") && !parts.host.startsWith("[") ? `[${parts.host}]` : parts.host
  const user = parts.user ? `${parts.user}@` : ""
  const port = parts.port && parts.port !== DEFAULT_SSH_PORT ? `:${parts.port}` : ""
  return `${user}${host}${port}`
}

// ── Runtime calls ────────────────────────────────────────────────────────────

/** A route that did not work, with the reason to show. */
export class RouteError extends Error {
  constructor(
    message: string,
    readonly status?: number,
    readonly code?: string,
  ) {
    super(message)
  }
}

/** gateway() errors read `Allternit API POST /x failed: 404 Not Found — {body}`; turn them into a RouteError. */
export function toRouteError(e: unknown, what: string): RouteError {
  const text = e instanceof Error ? e.message : String(e)
  const m = /failed: (\d{3})[^—]*(?:— (.*))?$/s.exec(text)
  if (!m) return new RouteError(text)
  const status = Number(m[1])
  let body: { message?: string; code?: string; error?: string } = {}
  try {
    body = JSON.parse(m[2] ?? "{}")
  } catch {}
  const code = body.code ?? body.error
  if (body.message) return new RouteError(body.message, status, code)
  if (status === 404)
    return new RouteError(`${what} is not available on this runtime (it may be older than this command, or only answers on your own computer).`, status, code)
  if (status === 503) return new RouteError(`${what} is unavailable right now. Try again in a moment.`, status, code)
  if (status === 401 || status === 403) return new RouteError(`The runtime refused ${what}. Open Allternit Desktop and sign in.`, status, code)
  return new RouteError(`${what} failed (${status}).`, status, code)
}

async function call<T>(what: string, path: string, init?: RequestInit): Promise<T> {
  try {
    return await gateway<T>(path, init)
  } catch (e) {
    throw toRouteError(e, what)
  }
}

const post = (body: unknown): RequestInit => ({ method: "POST", body: JSON.stringify(body) })

export type VaultKey = { id: string; name: string; fingerprint?: string; public_key?: string; key_type?: string }

export async function listVaultKeys(): Promise<VaultKey[]> {
  const rows = await call<VaultKey[] | { keys?: VaultKey[] }>("Listing SSH keys", "/api/v1/ssh-keys")
  return Array.isArray(rows) ? rows : (rows.keys ?? [])
}

/** The private key in the answer is dropped here on purpose. */
export async function generateVaultKey(name = "Gizzi CLI key"): Promise<VaultKey> {
  const k = await call<VaultKey>("Creating an SSH key", "/api/v1/ssh-keys/generate", post({ name }))
  return { id: k.id, name: k.name, fingerprint: k.fingerprint, public_key: k.public_key }
}

export async function getPublicKey(id: string): Promise<string> {
  const k = await call<VaultKey>("Reading the public key", `/api/v1/ssh-keys/${encodeURIComponent(id)}`)
  if (!k.public_key) throw new RouteError("That key has no public key to copy.")
  return k.public_key.trim()
}

/** `--key <id or name>`, `--new-key`, or the only key in the vault. Anything else is a plain question to answer. */
export async function resolveKey(opts: { key?: string; newKey?: boolean }): Promise<VaultKey> {
  if (opts.newKey) return generateVaultKey()
  const keys = await listVaultKeys()
  if (opts.key) {
    const hit = keys.find((k) => k.id === opts.key) ?? keys.find((k) => k.name.toLowerCase() === String(opts.key).toLowerCase())
    if (!hit) throw new RouteError(`No vault key with id or name "${opts.key}". Keys: ${keys.map((k) => `${k.name} (${k.id})`).join(", ") || "none"}.`)
    return hit
  }
  if (keys.length === 1) return keys[0]
  if (keys.length === 0) throw new RouteError("No SSH key in your vault yet. Add --new-key to make one, then the host can be given its public key.")
  throw new RouteError(`More than one SSH key in your vault. Pick one with --key <id>: ${keys.map((k) => `${k.name} (${k.id})`).join(", ")}.`)
}

// ── Connect and the result ──────────────────────────────────────────────────

export type ConnectState = "connected" | "auth_failed" | "unreachable" | "host_key_changed" | "error"

export type ConnectAnswer = {
  id?: string
  name?: string
  status?: string
  success?: boolean
  message?: string | null
  fingerprint?: string | null
  expected_fingerprint?: string | null
  host_key_fingerprint?: string | null
  key_id?: string | null
  key_installed?: boolean
  computer_id?: string | null
}

export type AddResult = {
  state: ConnectState
  connectionId?: string
  computerId?: string | null
  keyId?: string
  message?: string
  fingerprint?: string
  expectedFingerprint?: string
  keyInstalled?: boolean
}

const STATES: ConnectState[] = ["connected", "auth_failed", "unreachable", "host_key_changed"]

/** Map the runtime's connect answer to one result. Unknown statuses are errors, never "connected". */
export function mapConnectAnswer(a: ConnectAnswer, keyId?: string): AddResult {
  const status = String(a.status ?? "")
  const known = STATES.find((s) => s === status)
  const state: ConnectState = known ?? "error"
  return {
    state: state === "connected" && a.success === false ? "error" : state,
    connectionId: a.id,
    computerId: a.computer_id ?? undefined,
    keyId: a.key_id ?? keyId,
    message: a.message ?? undefined,
    fingerprint: a.fingerprint ?? a.host_key_fingerprint ?? undefined,
    expectedFingerprint: a.expected_fingerprint ?? undefined,
    keyInstalled: a.key_installed,
  }
}

/** Plain-word lines for a result. Never includes a password. */
export function describeResult(r: AddResult, label: string): string[] {
  switch (r.state) {
    case "connected":
      return [
        `Connected to ${label}.`,
        ...(r.keyInstalled ? ["Your Allternit key was added to the host, so later connects use the key."] : []),
        "It is saved and shows in your Computers list as a saved server.",
      ]
    case "auth_failed":
      return [
        `${label} refused the sign-in.${r.message ? " " + r.message : ""}`,
        "Give the host your public key (--copy-public-key), or enter its password once to add the key for you.",
      ]
    case "unreachable":
      return [`Could not reach ${label}.${r.message ? " " + r.message : ""}`, "Check the address and port, and that the host is on."]
    case "host_key_changed":
      return [
        `The host key for ${label} changed. Nothing was sent.`,
        `Saved key:  ${r.expectedFingerprint ?? "unknown"}`,
        `Seen now:   ${r.fingerprint ?? "unknown"}`,
        "If you did not expect this, do not connect.",
        ...(r.fingerprint
          ? [`If you changed this server's key yourself: gizzi computers add ${label} --trust-new-key ${r.fingerprint}`]
          : []),
      ]
    default:
      return [`${label} did not connect.${r.message ? " " + r.message : ""}`]
  }
}

export type NewConnection = { id: string; name?: string; computer_id?: string | null }

export async function createConnection(p: ParsedHost, keyId: string, name?: string): Promise<NewConnection> {
  return call<NewConnection>(
    "Saving the server",
    "/api/v1/ssh-connections",
    post({ name: name || hostForApi(p.host), host: hostForApi(p.host), port: p.port, username: p.user, auth_type: "key", key_id: keyId }),
  )
}

/** Connect once. `oneTimePassword` is sent in this request only: never stored, logged or returned. */
export async function connectConnection(id: string, keyId?: string, oneTimePassword?: string): Promise<AddResult> {
  const body = oneTimePassword ? { one_time_password: oneTimePassword } : {}
  const answer = await call<ConnectAnswer>("Connecting", `/api/v1/ssh-connections/${encodeURIComponent(id)}/connect`, post(body))
  return { ...mapConnectAnswer(answer, keyId), connectionId: answer.id ?? id }
}

/** Save the host, then connect. */
export async function addComputer(p: ParsedHost, key: { key?: string; newKey?: boolean }, name?: string): Promise<AddResult & { keyId: string }> {
  const vault = await resolveKey(key)
  const conn = await createConnection(p, vault.id, name)
  const result = await connectConnection(conn.id, vault.id)
  return { ...result, keyId: vault.id, computerId: result.computerId ?? conn.computer_id }
}

// ── Trust a changed host key (platform hostkey-api) ─────────────────────────

export type SavedConnection = {
  id: string
  name?: string
  host: string
  port: number
  username: string
  key_id?: string | null
  host_key_fingerprint?: string | null
}

/** The saved, pinned server for user@host:port. Trusting a key only applies to a host that has one pinned. */
export async function findPinnedConnection(p: ParsedHost): Promise<SavedConnection> {
  const rows = await call<SavedConnection[]>("Listing saved servers", "/api/v1/ssh-connections")
  const host = hostForApi(p.host).toLowerCase()
  const same = (Array.isArray(rows) ? rows : []).filter(
    (r) => String(r.host).toLowerCase() === host && Number(r.port) === p.port && r.username === p.user,
  )
  const pinned = same.filter((r) => r.host_key_fingerprint)
  const label = formatHost(p)
  if (!same.length) throw new RouteError(`No saved server for ${label}. Add it first: gizzi computers add ${label}`)
  if (!pinned.length) throw new RouteError(`${label} has no trusted key yet, so there is nothing to replace. Connect normally.`)
  if (pinned.length > 1)
    throw new RouteError(`Several saved servers match ${label} (${pinned.map((r) => r.id).join(", ")}). Remove the extras first.`)
  return pinned[0]
}

/** 409 body of trust-host-key. */
type TrustRefusalBody = {
  error?: string
  message?: string
  seen_fingerprint?: string | null
  given_fingerprint?: string | null
  trusted_fingerprint?: string | null
}

export type TrustResult = AddResult & {
  /** Set when nothing was trusted. */
  trustRefused?: { code: string; seenFingerprint?: string; givenFingerprint: string; trustedFingerprint?: string }
}

/**
 * Connect once so the runtime sees the server's key now, then trust `fingerprint`
 * only if it is that key. The runtime checks again and never pins a key it did
 * not see itself; a 409 is a refusal with both fingerprints.
 */
export async function trustNewKey(p: ParsedHost, fingerprint: string): Promise<TrustResult> {
  const given = fingerprint.trim()
  if (!given) throw new RouteError("Give the new key's fingerprint: --trust-new-key SHA256:...")
  const saved = await findPinnedConnection(p)
  const keyId = saved.key_id ?? undefined
  const first = await connectConnection(saved.id, keyId)
  if (first.state !== "host_key_changed") return first
  if (first.fingerprint !== given) {
    return {
      ...first,
      trustRefused: {
        code: "fingerprint_mismatch",
        seenFingerprint: first.fingerprint,
        givenFingerprint: given,
        trustedFingerprint: first.expectedFingerprint,
      },
    }
  }
  try {
    const answer = await gateway<ConnectAnswer>(
      `/api/v1/ssh-connections/${encodeURIComponent(saved.id)}/trust-host-key`,
      post({ fingerprint: given }),
    )
    return { ...mapConnectAnswer(answer, keyId), connectionId: answer.id ?? saved.id }
  } catch (e) {
    const err = toRouteError(e, "Trusting the new key")
    if (err.status !== 409) throw err
    const text = e instanceof Error ? e.message : String(e)
    let body: TrustRefusalBody = {}
    try {
      body = JSON.parse(/— (.*)$/s.exec(text)?.[1] ?? "{}")
    } catch {}
    return {
      ...first,
      message: err.message,
      trustRefused: {
        code: body.error ?? err.code ?? "trust_refused",
        seenFingerprint: body.seen_fingerprint ?? first.fingerprint,
        givenFingerprint: body.given_fingerprint ?? given,
        trustedFingerprint: body.trusted_fingerprint ?? first.expectedFingerprint,
      },
    }
  }
}

/** Plain-word lines for a trust attempt. */
export function describeTrust(r: TrustResult, label: string): string[] {
  if (r.trustRefused) {
    return [
      `Nothing was trusted for ${label}.${r.trustRefused.code === "fingerprint_mismatch" ? " The server shows a different key than the one you gave." : r.message ? " " + r.message : ""}`,
      `Server shows: ${r.trustRefused.seenFingerprint ?? "unknown"}`,
      `You gave:     ${r.trustRefused.givenFingerprint}`,
      `Still trusted: ${r.trustRefused.trustedFingerprint ?? "unknown"}`,
    ]
  }
  if (r.state === "connected" || r.state === "auth_failed" || r.state === "unreachable") {
    const lines = describeResult(r, label)
    return r.fingerprint ? [...lines, `Trusted key: ${r.fingerprint}`] : lines
  }
  return describeResult(r, label)
}

// ── Lists to pick from ──────────────────────────────────────────────────────

export type ConfigHost = { alias: string; hostname: string; user?: string | null; port: number; identity_file?: string | null }
export type FoundHost = { name: string; host: string; port: number; addresses?: string[]; services?: string[] }

export async function listConfigHosts(): Promise<{ hosts: ConfigHost[]; found: boolean; skippedIncludes: string[] }> {
  const r = await call<{ hosts?: ConfigHost[]; found?: boolean; skipped_includes?: string[] }>(
    "Reading ~/.ssh/config",
    "/api/v1/ssh-connections/config-hosts",
  )
  return { hosts: r.hosts ?? [], found: r.found !== false, skippedIncludes: r.skipped_includes ?? [] }
}

export async function discoverHosts(): Promise<FoundHost[]> {
  const r = await call<{ computers?: FoundHost[] }>("Scanning the local network", "/api/v1/computers/discover")
  return r.computers ?? []
}

export function configHostTarget(h: ConfigHost): { parsed: ParsedHost; name: string } {
  return { parsed: { user: h.user || DEFAULT_SSH_USER, host: h.hostname, port: h.port || DEFAULT_SSH_PORT }, name: h.alias }
}

export function foundHostTarget(h: FoundHost): { parsed: ParsedHost; name: string } {
  return { parsed: { user: DEFAULT_SSH_USER, host: h.addresses?.[0] ?? h.host, port: h.port || DEFAULT_SSH_PORT }, name: h.name }
}

/** "1,3", "2-4" or "all" to indexes (0-based) in range; anything else is an error. */
export function parseSelection(input: string, count: number): number[] {
  const text = input.trim().toLowerCase()
  if (text === "all") return Array.from({ length: count }, (_, i) => i)
  const out = new Set<number>()
  for (const part of text.split(/[,\s]+/).filter(Boolean)) {
    const m = /^(\d+)(?:-(\d+))?$/.exec(part)
    if (!m) throw new Error(`"${part}" is not a number from the list.`)
    const a = Number(m[1])
    const b = m[2] ? Number(m[2]) : a
    if (a < 1 || b > count || a > b) throw new Error(`"${part}" is outside 1-${count}.`)
    for (let i = a; i <= b; i++) out.add(i - 1)
  }
  return [...out].sort((x, y) => x - y)
}
