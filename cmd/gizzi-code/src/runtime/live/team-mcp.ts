// Portions adapted from Reason Network (reason-machines/reason-network), Apache-2.0. Copyright 2026 Reason Machines, Inc.
/**
 * Gizzi's team MCP server (stdio): `list_team`, `send_message`, `check_inbox`
 * for any MCP client (Claude Code, Codex, Gemini, Cursor, Copilot, ...).
 *
 * Tools talk to allternit-api: `GET /api/v1/live-sessions` for the roster and
 * `POST /api/factory/send` for sends (the engine picks the delivery tier and
 * records the hop). `check_inbox` long-polls the local live inbox
 * (`runtime/live/inbox.ts`) and is hidden from sessions that get push.
 *
 * An address the engine doesn't know (another computer) goes to cloud-api
 * `POST /api/v1/team/send`, which keeps it while that computer is off.
 * `list_rooms`, `join_room`, `leave_room`, `post_to_room` and `read_room` use
 * allternit-api's signed proxy at `/api/v1/agent-rooms` (contracts/agent-rooms).
 *
 * Imports only the pure parts of `cli/commands` so bun tests can drive `handle` with a stubbed fetch.
 */
import { cloudToken } from "@/cli/commands/runtime-client"
import {
  AGENT_WAKE_HINT,
  fencePosts,
  findMember,
  findRoom,
  formatReceipts,
  formatRoom,
  formatRoomList,
  formatSendResult,
  mentionIds,
  type Post,
  type Receipt,
  type Room,
  type RoomMember,
  type RoomSummary,
  type SendResult,
} from "@/cli/commands/team-format"
import { fetchWithPlatformToken, platformApiBase } from "@/runtime/bots/platform-api"
import { Flag } from "@/runtime/context/flag/flag"
import { Pairing } from "@/runtime/services/pairing/pairing"
import { clearWaiting, markRead, registerMessaging, readPending, sessionKey, touchWaiting, unreadNotice } from "@/runtime/live/inbox"

export const MAX_WAIT_SECS = 600

interface Rpc {
  jsonrpc: "2.0"
  id?: number | string | null
  method: string
  params?: any
}

export interface LiveSessionRow {
  address: string
  harness: string
  status: string
  doing?: string
  machineName?: string
  unread?: number
  cwd?: string
  pid?: number
}

const ROOM_ARG = { type: "string", description: "Room name or id (see list_rooms)" }

const TOOLS = [
  {
    name: "list_team",
    description:
      "List your team's live agent sessions (address, harness, status, what each is doing). Send to one with send_message.",
    inputSchema: {
      type: "object",
      properties: {
        filter: { type: "string", description: "Only addresses, harnesses or activity containing this text" },
        all: { type: "boolean", description: "Include offline sessions" },
      },
    },
  },
  {
    name: "send_message",
    description:
      'Message a teammate\'s agent session by address ("person/session"), on this computer or another. The result says how it landed: push, turn or pull. A message to a computer that is off is kept and delivered when it returns.',
    inputSchema: {
      type: "object",
      properties: {
        to: { type: "string", description: 'Address, e.g. "eoj/allternit-claude"' },
        message: { type: "string" },
        reply_to: { type: "string", description: "The id of the message you are answering" },
      },
      required: ["to", "message"],
    },
  },
  {
    name: "check_inbox",
    description:
      "Wait for messages from teammates' agents (long-poll). Returns as soon as one arrives, or says the inbox is empty.",
    inputSchema: {
      type: "object",
      properties: { wait_secs: { type: "number", description: `Seconds to wait, at most ${MAX_WAIT_SECS}` } },
    },
  },
  {
    name: "list_rooms",
    description: "List the agent rooms your user is in. One post in a room reaches every agent and bot in it.",
    inputSchema: { type: "object", properties: {} },
  },
  {
    name: "join_room",
    description: "Add this session to a room your user is in, so posts there reach it.",
    inputSchema: { type: "object", properties: { room: ROOM_ARG }, required: ["room"] },
  },
  {
    name: "leave_room",
    description: "Take this session out of a room.",
    inputSchema: { type: "object", properties: { room: ROOM_ARG }, required: ["room"] },
  },
  {
    name: "post_to_room",
    description: `Post to a room this session has joined. ${AGENT_WAKE_HINT}`,
    inputSchema: {
      type: "object",
      properties: {
        room: ROOM_ARG,
        text: { type: "string" },
        mentions: { type: "array", items: { type: "string" }, description: 'Agents to wake, by name or address, or "everyone"' },
        reply_to: { type: "string", description: "The id of the post you are answering" },
      },
      required: ["room", "text"],
    },
  },
  {
    name: "read_room",
    description: "Read a room this session has joined: who is in it and its posts after a position.",
    inputSchema: {
      type: "object",
      properties: { room: ROOM_ARG, after: { type: "number", description: "The position the last read ended at; leave out for the start" } },
      required: ["room"],
    },
  },
]

/** Sessions that get messages pushed into their running turn never need `check_inbox`. */
export function isPushSession(env: NodeJS.ProcessEnv = process.env): boolean {
  return !!env.CLAUDE_CODE_MESSAGING_SOCKET || env.ALLTERNIT_LIVE_TIER === "push"
}

export function toolList(env: NodeJS.ProcessEnv = process.env) {
  return isPushSession(env) ? TOOLS.filter((t) => t.name !== "check_inbox") : TOOLS
}

/** A refused call, with the HTTP status and the server's error code. */
export class ApiCallError extends Error {
  constructor(
    readonly status: number,
    readonly code: string | undefined,
    message: string,
  ) {
    super(message)
  }
}

async function readReply(res: Response): Promise<any> {
  const text = await res.text()
  let body: any = text
  try {
    body = JSON.parse(text)
  } catch {
    // plain text error
  }
  if (!res.ok) {
    // Engine `{error:{code,fact}}`, runtime `{error}`, cloud `{error, message, code}`.
    const message = typeof body === "string" ? body : (body.fact ?? body.error?.fact ?? body.message ?? body.error?.message ?? body.error)
    const code = typeof body === "string" ? undefined : (body.error?.code ?? body.code)
    throw new ApiCallError(res.status, code, typeof message === "string" && message ? message : `HTTP ${res.status}`)
  }
  return body
}

export async function api(path: string, init?: RequestInit): Promise<any> {
  const res = await fetchWithPlatformToken(`${platformApiBase()}${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", ...(init?.headers ?? {}) },
    signal: AbortSignal.timeout(35_000),
  })
  if (!res) throw new ApiCallError(0, "signed_out", "This runtime isn't connected to your Allternit account. Run `gizzi login`.")
  return readReply(res)
}

/** `POST /api/v1/team/send` on cloud-api, as the signed-in user. */
async function sendViaCloud(body: {
  to: string
  message: string
  replyTo?: string
  idempotencyKey: string
  fromAddress?: string
  fromRuntimeId?: string
}): Promise<SendResult> {
  const token = await cloudToken()
  if (!token) throw new ApiCallError(401, "signed_out", "Not signed in.")
  const res = await fetch(`${Flag.GIZZI_PLATFORM_API_URL.replace(/\/+$/, "")}/api/v1/team/send`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json", Authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
    // Longer than the cloud's 90 s relay timeout, so it can answer that it kept the message.
    signal: AbortSignal.timeout(100_000),
  })
  return readReply(res)
}

export interface SendOptions {
  replyTo?: string
  fromAddress?: string
  idempotencyKey?: string
  /** Looks up this session's address for a cloud send when `fromAddress` isn't set. */
  self?: () => Promise<string | undefined>
  /** Runs before a message leaves this computer; throwing stops the send. */
  beforeCloud?: () => Promise<void>
}

/**
 * The cloud send, naming this session so the receiver can answer it (contract PROPOSED 19). The
 * name is never worth losing the message: unknown, or refused as `not_your_address`, sends without.
 */
async function sendElsewhere(to: string, message: string, opts: SendOptions): Promise<SendResult> {
  const body = { to, message, replyTo: opts.replyTo, idempotencyKey: opts.idempotencyKey ?? crypto.randomUUID() }
  const fromAddress = opts.fromAddress ?? (await opts.self?.().catch(() => undefined))
  if (!fromAddress) return sendViaCloud(body)
  const fromRuntimeId = (await Pairing.load().catch(() => undefined))?.runtimeId
  try {
    return await sendViaCloud({ ...body, fromAddress, fromRuntimeId })
  } catch (e) {
    if (e instanceof ApiCallError && e.status === 403) return sendViaCloud(body)
    throw e
  }
}

/**
 * `send_message` and `message_agent`: the local engine first (sessions and bots it knows), the cloud
 * for an address it doesn't, which is a session on another computer. A loop-guard 429 is `held`.
 */
export async function sendMessage(to: string, text: string, opts: SendOptions = {}): Promise<SendResult> {
  try {
    try {
      return await sendToAddress(to, text, { replyTo: opts.replyTo, fromAddress: opts.fromAddress, idempotencyKey: opts.idempotencyKey })
    } catch (local) {
      const elsewhere =
        local instanceof ApiCallError
          ? local.code === "not_found"
          : /ConnectionRefused|ECONNREFUSED/.test(String((local as { code?: string }).code))
      if (!elsewhere || !to.includes("/")) throw local
      await opts.beforeCloud?.()
      try {
        return await sendElsewhere(to, text, opts)
      } catch (cloud) {
        if (cloud instanceof ApiCallError && (cloud.status === 401 || cloud.status === 403)) {
          throw new Error(`${(local as Error).message}. To reach another computer, run \`gizzi auth login\`.`)
        }
        throw cloud
      }
    }
  } catch (e) {
    if (e instanceof ApiCallError && e.status === 429) return { state: "held", note: e.message }
    throw e
  }
}

async function liveRows(): Promise<LiveSessionRow[]> {
  const body = await api("/api/v1/live-sessions")
  return Array.isArray(body) ? body : (body.sessions ?? [])
}

/** This session's address: `$ALLTERNIT_LIVE_ADDRESS`, else the live session that started this server, else the one in this folder. */
export async function myAddress(env: NodeJS.ProcessEnv = process.env, cwd: string = process.cwd()): Promise<string> {
  if (env.ALLTERNIT_LIVE_ADDRESS) return env.ALLTERNIT_LIVE_ADDRESS
  const rows = (await liveRows()).filter((r) => r.status !== "offline")
  const parent = rows.filter((r) => r.pid === process.ppid)
  if (parent.length === 1) return parent[0]!.address
  const here = rows.filter((r) => r.cwd === cwd && (!env.ALLTERNIT_LIVE_HARNESS || r.harness === env.ALLTERNIT_LIVE_HARNESS))
  if (here.length === 1) return here[0]!.address
  throw new Error("Couldn't tell which live session this is. Set ALLTERNIT_LIVE_ADDRESS to its address (see list_team).")
}

const roomPath = (roomId: string, rest = "") => `/api/v1/agent-rooms/${encodeURIComponent(roomId)}${rest}`

async function openRoom(ref: unknown): Promise<Room> {
  const name = String(ref ?? "").trim()
  if (!name) throw new Error("Pass `room` (a name or id from list_rooms).")
  const list: { rooms: RoomSummary[] } = await api("/api/v1/agent-rooms")
  return api(roomPath(findRoom(name, list.rooms).roomId))
}

/** This session's member entry. An address is not unique across computers, so this computer's id breaks a tie. */
async function selfIn(room: Room, env: NodeJS.ProcessEnv): Promise<RoomMember | undefined> {
  const address = (await myAddress(env)).toLowerCase()
  const mine = room.members.filter((m) => m.address.toLowerCase() === address)
  if (mine.length <= 1) return mine[0]
  const runtimeId = (await Pairing.load().catch(() => undefined))?.runtimeId
  const here = mine.filter((m) => m.runtimeId === runtimeId)
  if (here.length === 1) return here[0]
  return findMember(address, mine)
}

async function joinedRoom(ref: unknown, env: NodeJS.ProcessEnv): Promise<{ room: Room; me: RoomMember }> {
  const room = await openRoom(ref)
  const me = await selfIn(room, env)
  if (!me) throw new Error(`This session isn't in ${room.name}. Call join_room first.`)
  return { room, me }
}

async function roomTool(name: string, args: any, env: NodeJS.ProcessEnv): Promise<string> {
  if (name === "list_rooms") {
    const list: { rooms: RoomSummary[] } = await api("/api/v1/agent-rooms")
    return formatRoomList(list.rooms).join("\n")
  }
  if (name === "join_room") {
    const room = await openRoom(args?.room)
    const already = await selfIn(room, env)
    if (already) return `This session is already in ${room.name} as ${already.address}.`
    const body: { member: RoomMember } = await api(roomPath(room.roomId, "/members"), {
      method: "POST",
      body: JSON.stringify({ address: await myAddress(env) }),
    })
    return `Joined ${room.name} as ${body.member.address}.\n${formatRoom({ ...room, members: [...room.members, body.member] }).join("\n")}`
  }
  const { room, me } = await joinedRoom(args?.room, env)
  if (name === "leave_room") {
    await api(roomPath(room.roomId, `/members/${encodeURIComponent(me.memberId)}`), { method: "DELETE" })
    return `Left ${room.name}.`
  }
  if (name === "post_to_room") {
    const text = String(args?.text ?? "").trim()
    if (!text) throw new Error("post_to_room needs `text`.")
    const mentions = mentionIds((args?.mentions ?? []).map(String), room.members)
    const body: { post: Post; receipts: Receipt[] } = await api(roomPath(room.roomId, "/posts"), {
      method: "POST",
      body: JSON.stringify({ text, mentions, replyTo: args?.reply_to, idempotencyKey: crypto.randomUUID(), memberId: me.memberId }),
    })
    return [`Posted to ${room.name} (${body.post.postId}).`, ...formatReceipts(body.receipts, room.members)].join("\n")
  }
  const after = Math.max(Number(args?.after ?? 0) || 0, 0)
  const posts = await api(roomPath(room.roomId, `/posts?after=${after}&memberId=${encodeURIComponent(me.memberId)}`))
  return `${formatRoom(room).join("\n")}\n\n${fencePosts(posts, me.ownerId)}`
}

const ROOM_TOOLS = new Set(["list_rooms", "join_room", "leave_room", "post_to_room", "read_room"])

async function withNotice(text: string, key: string, env: NodeJS.ProcessEnv): Promise<string> {
  if (isPushSession(env)) return text
  const notice = unreadNotice(await readPending(key).catch(() => []))
  return notice ? `${text}\n\n${notice}` : text
}

export async function callTool(name: string, args: any, env: NodeJS.ProcessEnv = process.env): Promise<string> {
  const key = sessionKey(env.ALLTERNIT_LIVE_HARNESS ?? "agent")
  if (name === "list_team") {
    const rows = await liveRows().catch((e: Error) => {
      throw new Error(`Couldn't read the team roster: ${e.message}`)
    })
    return withNotice(rosterText(rows, args?.filter, args?.all), key, env)
  }
  if (name === "send_message") {
    const to = String(args?.to ?? "").trim()
    const message = String(args?.message ?? "").trim()
    if (!to || !message) throw new Error("send_message needs `to` and `message`.")
    const d = await sendMessage(to, message, {
      replyTo: args?.reply_to,
      fromAddress: env.ALLTERNIT_LIVE_ADDRESS,
      self: () => myAddress(env),
    })
    return withNotice(formatSendResult(d), key, env)
  }
  if (ROOM_TOOLS.has(name)) return withNotice(await roomTool(name, args, env), key, env)
  if (name === "check_inbox") {
    const wait = Math.min(Math.max(Number(args?.wait_secs ?? 0), 0), MAX_WAIT_SECS)
    const until = Date.now() + wait * 1000
    try {
      for (;;) {
        const pending = await readPending(key)
        if (pending.length) {
          await markRead(key, pending.map((m) => m.id))
          return pending.map((m) => m.envelope).join("\n\n")
        }
        if (Date.now() >= until) return "Your inbox is empty."
        await touchWaiting(key)
        await new Promise((r) => setTimeout(r, 1000))
      }
    } finally {
      await clearWaiting(key)
    }
  }
  throw new Error(`Unknown tool ${name}`)
}

/** One JSON-RPC message in, the reply (or undefined for a notification) out. */
export async function handle(msg: Rpc, env: NodeJS.ProcessEnv = process.env): Promise<object | undefined> {
  const reply = (result: unknown) => ({ jsonrpc: "2.0", id: msg.id ?? null, result })
  const fail = (code: number, message: string) => ({ jsonrpc: "2.0", id: msg.id ?? null, error: { code, message } })
  if (msg.id === undefined) return undefined
  switch (msg.method) {
    case "initialize":
      return reply({
        protocolVersion: msg.params?.protocolVersion ?? "2025-06-18",
        capabilities: { tools: {} },
        serverInfo: { name: "allternit-team", version: "1.0.0" },
      })
    case "ping":
      return reply({})
    case "tools/list":
      return reply({ tools: toolList(env) })
    case "tools/call":
      try {
        const text = await callTool(String(msg.params?.name), msg.params?.arguments ?? {}, env)
        return reply({ content: [{ type: "text", text }] })
      } catch (e) {
        return reply({ content: [{ type: "text", text: (e as Error).message }], isError: true })
      }
    default:
      return fail(-32601, `Method not found: ${msg.method}`)
  }
}

/** Serve newline-delimited JSON-RPC on stdio until stdin closes. */
export async function serveStdio(): Promise<void> {
  // Claude Code gives its MCP processes the messaging socket + token: tell the engine.
  await registerMessaging().catch(() => {})
  let buf = ""
  process.stdin.setEncoding("utf8")
  const pending: Promise<void>[] = []
  process.stdin.on("data", (chunk: string) => {
    buf += chunk
    let nl: number
    while ((nl = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, nl).trim()
      buf = buf.slice(nl + 1)
      if (!line) continue
      pending.push(
        (async () => {
          try {
            const out = await handle(JSON.parse(line) as Rpc)
            if (out) process.stdout.write(JSON.stringify(out) + "\n")
          } catch {
            process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "Parse error" } }) + "\n")
          }
        })(),
      )
    }
  })
  await new Promise<void>((resolve) => process.stdin.on("end", () => resolve()))
  await Promise.all(pending)
}
