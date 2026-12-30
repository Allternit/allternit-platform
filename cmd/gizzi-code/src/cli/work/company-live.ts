/**
 * `gizzi company` against the real account.
 *
 * The record is cloud-api `/api/v1/account-projects`. That route takes a signed-in session or a paired
 * runtime's signed request (`routes/account_projects.rs`; API keys and a bare device token are refused),
 * so this signs each call with the `gizzi login` pairing: HMAC-SHA256 over
 * `<ts>.<METHOD>.<path>.<sha256(body)>`, keyed by sha256(device token) (`routes/runtime_events.rs`).
 * The workspace is the organization recorded at pairing, which is what the server holds for this computer.
 * Bots and threads are allternit-api, as `gizzi agents bot threads` uses them.
 */
import { createHash, createHmac } from "node:crypto"
import fs from "node:fs/promises"
import path from "node:path"
import { Global } from "@/runtime/context/global/index"
import { Flag } from "@/runtime/context/flag/flag"
import { Pairing } from "@/runtime/services/pairing/pairing"
import { PlatformApiError, PlatformSignedOutError, platformRequest } from "@/runtime/bots/platform-api"
import { followThread, parseModelRef, sendThreadTurn, threadApi, turnContextTokens } from "@/runtime/bots/platform-threads"
import { cloudInferenceToken, cloudOrigin } from "@/runtime/providers/discovery/allternit-cloud"
import { AccountError, CapError, type Bot, type Cap, type Deps, type Row } from "@/cli/work/company"

const ACCOUNT = "/api/v1/account-projects"
const SEAT_CAPS = "/api/v1/office/seat-caps"

async function signedIn(): Promise<Pairing.Stored & { runtimeId: string; userId: string; deviceToken: string }> {
  const stored = await Pairing.load().catch(() => undefined)
  if (!Pairing.tokenUsable(stored) || !stored.runtimeId || !stored.userId)
    throw new Error("Sign in to Allternit first: run `gizzi login`.")
  return stored as Pairing.Stored & { runtimeId: string; userId: string; deviceToken: string }
}

export function signRuntime(deviceToken: string, ts: number, method: string, pathname: string, body: string): string {
  const key = createHash("sha256").update(deviceToken).digest("hex")
  const hash = createHash("sha256").update(body).digest("hex")
  return `v1=${createHmac("sha256", key).update(`${ts}.${method}.${pathname}.${hash}`).digest("hex")}`
}

async function account<T>(
  who: { runtimeId: string; deviceToken: string },
  method: "GET" | "PATCH",
  pathname: string,
  query = "",
  body?: unknown,
): Promise<T> {
  const text = body === undefined ? "" : JSON.stringify(body)
  const ts = Math.floor(Date.now() / 1000)
  let res: Response
  try {
    res = await fetch(`${Flag.GIZZI_PLATFORM_API_URL.replace(/\/+$/, "")}${pathname}${query}`, {
      method,
      headers: {
        ...(body === undefined ? {} : { "content-type": "application/json" }),
        "x-allternit-runtime-id": who.runtimeId,
        "x-allternit-runtime-ts": String(ts),
        "x-allternit-runtime-sig": signRuntime(who.deviceToken, ts, method, pathname, text),
      },
      body: body === undefined ? undefined : text,
      signal: AbortSignal.timeout(15_000),
    })
  } catch {
    throw new AccountError("offline")
  }
  if (!res.ok) throw new AccountError(res.status === 401 ? "signin" : "failed")
  return (await res.json()) as T
}

function parseObject(v: unknown): Record<string, any> {
  if (typeof v === "string") {
    try {
      v = JSON.parse(v)
    } catch {
      return {}
    }
  }
  return v && typeof v === "object" ? (v as Record<string, any>) : {}
}

/** allternit-api `GET /api/v1/agents` rows that are bots. */
async function listBots(): Promise<Bot[]> {
  const body = await platformRequest<{ agents?: any[] }>("GET", "/api/v1/agents", undefined, { timeoutMs: 15_000 })
  if (!Array.isArray(body?.agents)) throw new Error("The account did not return its bots.")
  return body.agents
    .filter((a) => [a.is_bot, a.isBot, parseObject(a.config).isBot].some((v) => v === true || v === 1))
    .map((a) => {
      const model = String(a.model ?? "")
      const config = parseObject(a.config)
      const profile = parseObject(a.bot_profile ?? a.botProfile ?? config.botProfile)
      return {
        id: String(a.id),
        name: String(profile.displayName || a.name || a.id),
        aka: [a.name, profile.handle].filter((x): x is string => typeof x === "string" && !!x),
        model: parseModelRef(model) ?? (model && a.provider ? { providerID: String(a.provider), modelID: model } : undefined),
        config,
        systemPrompt: String(a.system_prompt ?? a.systemPrompt ?? ""),
        description: String(a.description ?? ""),
        owns: Array.isArray(a.owns) ? a.owns.map(String) : [],
      }
    })
}

/** allternit-api seat rules, with failures named for the person. */
async function seatCaps<T>(method: "GET" | "PUT", pathname: string, body?: unknown): Promise<T> {
  try {
    return await platformRequest<T>(method, pathname, body, { timeoutMs: 15_000 })
  } catch (e) {
    if (e instanceof PlatformSignedOutError) throw new CapError("signin")
    if (e instanceof PlatformApiError)
      throw new CapError(
        e.status === 404 ? "old" : e.status === 409 ? "changed" : e.status === 401 ? "signin" : "failed",
      )
    // A reply that is not JSON came from something without the route; anything else never arrived.
    throw new CapError(e instanceof SyntaxError ? "old" : "offline")
  }
}

/** One question to the person's Allternit model (Cloud's default), as gizzi's own chat signs it. */
async function model(system: string, user: string): Promise<string> {
  const token = await cloudInferenceToken()
  if (!token) throw new Error("Sign in to Allternit first: run `gizzi login`.")
  const headers = { Authorization: `Bearer ${token}`, "content-type": "application/json" }
  const signal = AbortSignal.timeout(60_000)
  const listed = await fetch(`${cloudOrigin()}/v1/models`, { headers, signal })
  if (!listed.ok) throw new Error("The model could not answer. Try again.")
  const rows = ((await listed.json()) as { data?: any[] }).data ?? []
  const offered = rows.filter((m) => !(m.hidden || m.extra?.hidden))
  const chosen = (offered.find((m) => m.default || m.extra?.default) ?? offered[0])?.id
  if (!chosen) throw new Error("No model is available on your account.")
  const res = await fetch(`${cloudOrigin()}/v1/chat/completions`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model: chosen,
      stream: false,
      messages: [
        { role: "system", content: system },
        { role: "user", content: user },
      ],
    }),
    signal,
  })
  if (!res.ok)
    throw new Error(res.status === 402 ? "Your plan has no model use left for this." : "The model could not answer. Try again.")
  return ((await res.json()) as { choices?: { message?: { content?: string } }[] }).choices?.[0]?.message?.content ?? ""
}

/** A device copy per account and workspace, readable only by this user. */
function files(userId: string, org: string) {
  const dir = path.join(Global.Path.data, "company")
  const base = `${userId}.${org}`.replace(/[^A-Za-z0-9_.-]/g, "_")
  const read = async <T>(file: string): Promise<T | undefined> => {
    try {
      return JSON.parse(await fs.readFile(path.join(dir, file), "utf8")) as T
    } catch {
      return undefined
    }
  }
  const write = async (file: string, value: unknown) => {
    await fs.mkdir(dir, { recursive: true, mode: 0o700 })
    const target = path.join(dir, file)
    const temp = `${target}.${process.pid}.tmp`
    await fs.writeFile(temp, JSON.stringify(value), { mode: 0o600 })
    await fs.rename(temp, target)
  }
  return {
    /** Never writes over an older copy. */
    backup: async (copy: unknown) => {
      const kept = path.join(dir, "backups")
      await fs.mkdir(kept, { recursive: true, mode: 0o700 })
      const file = path.join(kept, `${base}.${new Date().toISOString().replace(/[:.]/g, "-")}.json`)
      await fs.writeFile(file, JSON.stringify(copy), { mode: 0o600, flag: "wx" })
      return file
    },
    read: () => read<any>(`${base}.json`),
    write: (kept: unknown) => write(`${base}.json`, kept),
    readTried: () => read<any>(`${base}.job.json`),
    writeTried: (tried: unknown) =>
      tried === undefined ? fs.rm(path.join(dir, `${base}.job.json`), { force: true }) : write(`${base}.job.json`, tried),
  }
}

export async function liveDeps(options: { org?: string; say: (line: string) => void }): Promise<Deps> {
  const who = await signedIn()
  const org = options.org?.trim() || who.organizationId || "personal"
  const { backup, ...cache } = files(who.userId, org)
  return {
    org,
    who: who.userEmail || who.userId,
    backup,
    account: {
      list: async () => (await account<{ projects?: Row[] }>(who, "GET", ACCOUNT, "?kind=bot")).projects ?? [],
      patch: async (id, body) => {
        await account(who, "PATCH", `${ACCOUNT}/${encodeURIComponent(id)}`, "", body)
      },
    },
    cache,
    bots: {
      list: listBots,
      create: async (body) => {
        const made = await platformRequest<{ agent?: { id?: unknown } }>("POST", "/api/v1/agents", body, { timeoutMs: 30_000 })
        if (typeof made?.agent?.id !== "string") throw new Error("The account did not say which bot it made.")
        return made.agent.id
      },
      update: async (id, body) => {
        await platformRequest("PATCH", `/api/v1/agents/${encodeURIComponent(id)}`, body, { timeoutMs: 15_000 })
      },
      createThread: (input) => threadApi.create({ ...input, kind: "task", createdBy: "user" }),
      send: async (created, text, bot) => {
        const thread = await threadApi.get(created.id)
        const reply = await sendThreadTurn(thread, text, { model: bot.model })
        await followThread(thread, { tokensUsed: turnContextTokens(reply) })
        const error = reply.metadata?.error
        if (!error) return { reply: reply.content }
        const why = reply.content?.trim() || (error as { message?: string }).message || ""
        return { reply: "", failed: why }
      },
    },
    caps: {
      list: async () => {
        const body = await seatCaps<{ caps?: Cap[] }>("GET", SEAT_CAPS)
        if (!Array.isArray(body?.caps)) throw new CapError("old")
        return body.caps
      },
      put: async (botId, cap) => {
        await seatCaps("PUT", `${SEAT_CAPS}/${encodeURIComponent(botId)}`, cap)
      },
    },
    model,
    say: options.say,
    now: () => Date.now(),
  }
}
