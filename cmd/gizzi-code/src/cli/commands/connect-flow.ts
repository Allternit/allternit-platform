import * as prompts from "@clack/prompts"
import QRCode from "qrcode"
import { UI } from "@/cli/ui"
import {
  ConnectFailure,
  DisclosureRequired,
  copyToClipboard,
  disconnect,
  fetchCatalog,
  listRows,
  pollLogin,
  startConnect,
  submit,
  type Login,
} from "@/cli/commands/connect-run"
import { DEFAULT_ROWS, GROUP_ORDER, findEntry, nameOf, matchesStatus, renderCatalog, renderHub, resolve, statusText, unavailableText, type Entry, type Row, type StatusFilter } from "@/cli/commands/connect-model"

const say = (s = "") => process.stdout.write(s + "\n")

async function readSecret(message: string, hidden: boolean): Promise<string> {
  if (!process.stdin.isTTY) {
    // Piped input: one line, sharing the reader the disclosure prompt uses.
    const { readLine } = await import("@/cli/commands/connect-chatgpt")
    return (await readLine()).trim()
  }
  const v = hidden ? await prompts.password({ message }) : await prompts.text({ message })
  if (prompts.isCancel(v)) throw new UI.CancelledError()
  return String(v).trim()
}

async function qr(url: string) {
  say(await QRCode.toString(url, { type: "terminal", small: true }))
}

async function waitForDone(id: string, row: Row, login: Login) {
  say("Waiting for you to finish. Press Ctrl+C to stop.")
  const r = await pollLogin(id, row.source, login.expires_at)
  if (r.status === "done") {
    const done = r.row ?? row
    say(statusText(findEntry(id) ?? { id, group: "brains", name: id }, { ...done, state: done.state ?? "on" }))
    return
  }
  throw new ConnectFailure(r.status === "expired" ? "The code expired. Run the command again." : "Could not connect. Try again.")
}

/**
 * An id the built-in list does not know: look it up in the live catalog (§11).
 * A `<provider>-key` entry runs the key flow; an app is connected on this
 * computer (`connectApp`). Anything else says where to connect it.
 */
async function entryFromCatalog(id: string): Promise<{ entry: Entry; row: Row } | "handled" | undefined> {
  const res = await fetchCatalog({ q: id, limit: 60 })
  const hit = res.entries.find((x) => x.id === id.toLowerCase())
  if (!hit) return undefined
  const entry: Entry = { id: hit.id, group: hit.group, name: hit.name, blurb: hit.blurb, runsOn: hit.runs_on }
  if (hit.group === "brains" && hit.id.endsWith("-key")) return { entry, row: { id: hit.id, state: "off", runs_on: "server" } }
  if (hit.group === "apps") {
    await connectApp(hit.id, hit.name)
    return "handled"
  }
  say(`${hit.name}: Runs on a computer. Open Settings \u203a Connections in Allternit to connect it.`)
  process.exitCode = 1
  return "handled"
}

type AppConnect = {
  status?: string
  error?: string
  message?: string
  account?: string
  authorize_url?: string
  user_code?: string
  verification_uri?: string
}

const APP_WAIT_MS = 5 * 60_000

/**
 * Connect an app on this computer through allternit-api:
 * `POST /api/v1/connectors/:id/connect`, then the browser sign-in, then
 * `GET /api/v1/connectors/:id` (or `POST …/poll` for a device code) until it
 * reads connected. A typed key is hidden and never printed.
 */
async function connectApp(id: string, name: string) {
  const { platformFetch } = await import("@/runtime/bots/platform-api")
  const path = `/api/v1/connectors/${encodeURIComponent(id)}`
  async function call(method: "GET" | "POST", suffix = "", body?: object) {
    const res = await platformFetch(method, path + suffix, body, { timeoutMs: 60_000 }).catch((e) => {
      if ((e as Error).name === "PlatformSignedOutError") throw e
      throw new ConnectFailure(`${name} runs on a computer, and Allternit isn't running on this one. Start the desktop app or \`gizzi serve\`, then try again.`)
    })
    const doc = (await res.json().catch(() => ({}))) as AppConnect & { connection?: { status?: string; account?: string } }
    return { ok: res.ok, doc }
  }
  const done = (account?: string) => say(`${name}: Connected${account ? ` · ${account}` : ""}`)
  const connection = async () => (await call("GET")).doc.connection

  const before = await connection()
  if (before?.status === "connected") return done(before.account)

  let { ok, doc } = await call("POST", "/connect", {})
  if (doc.error === "api_key_required") {
    const key = await readSecret(`Paste the ${name} key (hidden)`, true)
    if (!key) throw new ConnectFailure("No key given.")
    ;({ ok, doc } = await call("POST", "/connect", { api_key: key }))
    // A provider may repeat what it was sent in its refusal.
    if (doc.message) doc.message = doc.message.split(key).join("[key]")
  }
  if (doc.error === "custom_credential_requires_values")
    throw new ConnectFailure(`${name} needs several values. Connect it in Allternit, under Settings \u203a Connections.`)
  if (ok && doc.status === "connected") return done(doc.account)

  const device = doc.status === "device_authorization_required"
  const url = device ? doc.verification_uri : doc.authorize_url
  if (!ok || !url || (!device && doc.status !== "authorization_required"))
    throw new ConnectFailure(doc.message ?? `${name} could not be connected (${doc.error ?? doc.status ?? "no answer"}).`)
  if (!/^https?:\/\//i.test(url)) throw new ConnectFailure(`${name} gave a sign-in address that is not a web page.`)
  if (device && doc.user_code) {
    say(`Code: ${doc.user_code}`)
    if (await copyToClipboard(doc.user_code)) say("The code is copied. Paste it on the page.")
  }
  say(`Open: ${url}`)
  const { default: open } = await import("open")
  await open(url).catch(() => undefined)

  say("Waiting for you to finish. Press Ctrl+C to stop.")
  const deadline = Date.now() + APP_WAIT_MS
  while (Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 5_000))
    if (device) {
      const poll = (await call("POST", "/poll")).doc
      if (poll.status === "connected") return done(poll.account)
      if (poll.status === "error" || poll.error) throw new ConnectFailure(`${name} was not approved. Run the command again.`)
    } else {
      const now = await connection()
      if (now?.status === "connected") return done(now.account)
    }
  }
  throw new ConnectFailure(`${name} is not connected yet. Run the command again after you approve it.`)
}

async function connectOne(id: string, rows: Row[]) {
  let entry = findEntry(id)
  let row: Row | undefined
  if (entry) row = resolve(rows).find((x) => x.entry.id === entry!.id)!.row
  else {
    const found = await entryFromCatalog(id)
    if (found === "handled") return
    if (!found) throw new ConnectFailure(`No connection called "${id}". Run \`gizzi connect\` to see the list, or \`gizzi connect more\` for more.`)
    entry = found.entry
    row = found.row
  }
  if (row.available === false) {
    say(`${entry.name}: ${unavailableText(entry, row)}`)
    process.exitCode = 1
    return
  }
  const res = await startWithDisclosure(entry.id, row)
  if (!res) return
  const login = res.login
  if (!login) {
    say(`${entry.name}: ${res.state === "on" ? "Connected" : "Connecting…"}`)
    return
  }
  say(`${entry.name}`)
  switch (login.kind) {
    case "paste": {
      const key = await readSecret("Paste the key (hidden)", true)
      if (!key) throw new ConnectFailure("No key given.")
      const updated = await submit(entry.id, row.source, key)
      say(statusText(entry, { ...updated, state: updated.state ?? "on" }))
      return
    }
    case "device_code": {
      const url = login.url_with_code ?? login.url
      say(`Code: ${login.code}`)
      if (url) say(`Open: ${url}`)
      if (login.code && (await copyToClipboard(login.code))) say("The code is copied. Paste it on the page.")
      return waitForDone(entry.id, row, login)
    }
    case "link_paste": {
      if (login.url) say(`Open: ${login.url}`)
      say("Approve there, then copy the code it shows.")
      const code = await readSecret("Paste the code", false)
      if (!code) throw new ConnectFailure("No code given.")
      await submit(entry.id, row.source, code)
      return waitForDone(entry.id, row, login)
    }
    case "scan": {
      if (login.url) {
        await qr(login.url)
        say(`Or open: ${login.url}`)
      }
      return waitForDone(entry.id, row, login)
    }
    case "pair": {
      if (login.code) say(`Pairing code: ${login.code}`)
      if (login.url) say(`Open: ${login.url}`)
      return waitForDone(entry.id, row, login)
    }
    case "oauth":
    case "browser_redirect": {
      if (login.url) {
        say(`Open: ${login.url}`)
        const { default: open } = await import("open")
        await open(login.url).catch(() => undefined)
      }
      return waitForDone(entry.id, row, login)
    }
  }
}

/**
 * POST connect; a runner row answers 409 `disclosure_required` until this
 * account accepts the current version (§9.2). The text is the server's, shown
 * as given; only "y" accepts, and the connect is sent again with
 * `accept_disclosure`. Declining sends nothing and points at the key row.
 */
async function startWithDisclosure(id: string, row: Row) {
  try {
    return await startConnect(id, row.source)
  } catch (e) {
    if (!(e instanceof DisclosureRequired)) throw e
    const { askAccept } = await import("@/cli/commands/connect-chatgpt")
    if (!(await askAccept(e.disclosure))) {
      const fallback = row.fallbacks?.[0] ?? DEFAULT_ROWS[id]?.fallbacks?.[0]
      say(fallback ? `Not connected. ${e.disclosure.decline_label}: gizzi connect ${fallback}` : "Not connected.")
      process.exitCode = 1
      return undefined
    }
    return startConnect(id, row.source, { acceptDisclosure: e.disclosure.version })
  }
}

export async function runConnect(opts: {
  id?: string
  target?: string
  disconnect: boolean
  json: boolean
  acceptDisclosure?: string
  open?: boolean
  search?: string
  status?: string
}) {
  // ChatGPT signs in on this computer (§9.9): `gizzi connect chatgpt`,
  // `gizzi connect status chatgpt`, `gizzi connect disconnect chatgpt` (all take --json).
  const verb = opts.id === "status" || opts.id === "disconnect" ? opts.id : undefined
  const subject = (verb ? opts.target : opts.id)?.toLowerCase()
  if (subject === "free-key" && verb !== "disconnect" && !opts.disconnect) {
    try { await freeKeyFlow(opts.json, verb === "status", opts.open !== false) }
    catch (error) { UI.error(error instanceof ConnectFailure ? error.message : "Free key setup stopped."); process.exitCode = 1 }
    return
  }
  if (subject === "chatgpt") {
    const chatgpt = await import("@/cli/commands/connect-chatgpt")
    if (verb === "status") process.exitCode = await chatgpt.runChatgptStatus({ json: opts.json })
    else if (verb === "disconnect" || opts.disconnect) process.exitCode = await chatgpt.runChatgptDisconnect({ json: opts.json })
    else process.exitCode = await chatgpt.runChatgptConnect({ json: opts.json, acceptDisclosure: opts.acceptDisclosure, open: opts.open })
    return
  }
  if (verb && !subject) {
    UI.error(`Name the connection: gizzi connect ${verb} <name>`)
    process.exitCode = 1
    return
  }
  if (verb === "disconnect") opts = { ...opts, id: subject, disconnect: true }
  if (opts.status && opts.status !== "connected" && opts.status !== "needs") {
    UI.error("--status takes connected or needs.")
    process.exitCode = 1
    return
  }
  const status = opts.status as StatusFilter | undefined
  try {
    if (opts.id === "more") {
      const group = opts.target?.toLowerCase()
      const res = await fetchCatalog({ group, q: opts.search?.trim().slice(0, 64) || undefined })
      if (opts.json) return say(JSON.stringify(res, null, 2))
      say(renderCatalog(res).join("\n"))
      if (!group) say(`Narrow to one group: gizzi connect more <${GROUP_ORDER.join("|")}>`)
      return
    }
    const rows = await listRows()
    if (!opts.id) {
      if (opts.json) return say(JSON.stringify(status ? resolve(rows).filter((x) => matchesStatus(x.row, status)).map((x) => x.row) : rows, null, 2))
      say(renderHub(rows, status).join("\n"))
      say("Connect one: gizzi connect <name>   Remove one: gizzi connect <name> --disconnect")
      return
    }
    if (opts.disconnect) {
      const entry = findEntry(opts.id)
      if (!entry) throw new ConnectFailure(`No connection called "${opts.id}". Run \`gizzi connect\` to see the list.`)
      const row = resolve(rows).find((x) => x.entry.id === entry.id)!.row
      await disconnect(entry.id, row.source)
      say(`${nameOf(entry.id)}: Not connected`)
      return
    }
    if (verb === "status") {
      const entry = findEntry(subject!)
      if (!entry) throw new ConnectFailure(`No connection called "${subject}". Run \`gizzi connect\` to see the list.`)
      const row = resolve(rows).find((x) => x.entry.id === entry.id)!.row
      if (opts.json) return say(JSON.stringify(row))
      return say(`${entry.name}: ${row.available === false ? unavailableText(entry, row) : statusText(entry, row)}`)
    }
    await connectOne(opts.id, rows)
  } catch (e) {
    if (e instanceof UI.CancelledError) throw e
    UI.error((e as Error).message)
    process.exitCode = 1
  }
}

async function freeKeyFlow(json: boolean, status: boolean, openPage: boolean) {
  const { personToken } = await import("@/runtime/providers/person-plan/rules")
  const { cloudOrigin } = await import("@/runtime/providers/discovery/allternit-cloud")
  const session = personToken()
  if (!session) throw new ConnectFailure("Sign in with gizzi login first.")
  async function request(method: string, body?: object) {
    const response = await fetch(cloudOrigin() + "/api/v1/inference/free-keys", {
      method, redirect: "error", signal: AbortSignal.timeout(55_000),
      headers: { Authorization: "Bearer " + session, "Content-Type": "application/json" },
      body: body && JSON.stringify(body),
    })
    if (!response.ok) throw new ConnectFailure(response.status === 409
      ? "Setup expired. Start again." : response.status === 429
      ? "Limit reached. Wait before retrying." : "Check your account and key, then try again.")
    return response.json() as Promise<any>
  }
  type Row = { name: string; provider_id: string; revision: string; masked?: string; enabled: boolean;
    disclosure: string; restriction: string; key_url: string; dashboard: string; model?: string }
  const rows: Row[] = (await request("GET")).providers
  const summary = rows.map(r => ({ name: r.name, status: r.model ? "your free key" : r.enabled ? "available" : r.restriction }))
  if (json || status || !process.stdin.isTTY || !process.stdout.isTTY || !rows.length) {
    say(json ? JSON.stringify(summary) : summary.map(r => r.name + " · " + r.status).join("\n") || "No providers available.")
    return
  }
  const choice = await prompts.select({ message: "Choose a provider", options: rows.map(r => ({ label: r.name, value: r.provider_id })) })
  const row = rows.find(r => r.provider_id === choice)
  if (!row) return
  say(row.disclosure)
  if (!row.enabled) { say(row.restriction); return }
  if (await prompts.confirm({ message: "Are you 18+, eligible and willing to share chats with this provider?", initialValue: false }) !== true) return
  say(row.key_url)
  if (openPage) {
    const { default: open } = await import("open")
    await open(row.key_url).catch(() => undefined)
  }
  const api_key = await readSecret("Paste key for a short test without chat history. This can use quota.", true)
  if (!api_key) return
  const input = { provider_id: row.provider_id, api_key, accepted: true, revision: row.revision }
  const checked = await request("POST", input)
  say("Requests remaining this window · " + (checked.limits.remaining ?? "Unavailable") + " · " + row.dashboard)
  const question = row.masked ? "Replace " + row.masked + " across your account?" : "Save this free key encrypted in your account?"
  if (await prompts.confirm({ message: question, initialValue: false }) !== true) return
  await request("PUT", { ...input, proof: checked.proof, replace: !!row.masked })
  say(row.name + " · your free key. Choose it for text chat. No automatic switches.")
}
