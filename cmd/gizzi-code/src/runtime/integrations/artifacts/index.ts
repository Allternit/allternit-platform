/**
 * Artifacts v2 store client (docs/design/artifacts-v2.md §3, §5).
 *
 * The model tools `artifact_create` / `artifact_update` / `artifact_read`
 * write to the one account-level store in allternit-cloud-api
 * (`/api/v2/artifacts`). When this process has no cloud credential the cloud
 * rejects, or the network fails, the tools still succeed: gizzi mints the id
 * itself (`art_` + ULID) and returns the full payload with `persisted: false`,
 * and the app persists it with an idempotent create under the same id.
 *
 * Base URL: ALLTERNIT_CLOUD_API_URL, else GIZZI_PLATFORM_API_URL (the
 * cloud-api origin pairing already uses), else https://api.allternit.com.
 * Credentials, in order: ALLTERNIT_API_KEY, ALLTERNIT_API_TOKEN, then the
 * `gizzi login` / `gizzi pair` device token. GIZZI_ARTIFACTS_OFFLINE=1 skips
 * the cloud entirely (the app persists every artifact).
 */
import { ulid } from "ulid"
import { CLOUD_URLS } from "@/shared/constants/cloudUrls"
import { Pairing } from "@/runtime/services/pairing/pairing"
import type { MessageV2 } from "@/runtime/session/message-v2"
import { Log } from "@/shared/util/log"
import { parseAnswerEnvelope, ANSWER_BODY_FORMAT } from './answer-contract'

export namespace Artifacts {
  const log = Log.create({ service: "artifacts" })

  /** kind → accepted body formats; the first is the default. Mirrors §1. */
  export const FORMATS = {
    doc: ["application/vnd.allternit.doc+json", "text/markdown"],
    sheet: ["application/vnd.allternit.sheet+json"],
    slides: ["application/vnd.allternit.slides+json"],
    design: ["application/vnd.allternit.design+json", "text/html"],
    dashboard: ["application/vnd.allternit.dashboard+json", "application/vnd.allternit.openui"],
    ops: ["application/vnd.allternit.ops+json"],
    motion: ["application/vnd.allternit.motion+json"],
    page: ["text/html", "text/markdown"],
    card: ["application/vnd.allternit.answer+json"],
    diagram: ["text/vnd.mermaid", "image/svg+xml"],
    image: ["text/uri-list"],
    code: ["text/plain"],
    // Written by plan_exit only (see savePlan); not an artifact_create kind.
    plan: ["text/markdown"],
  } as const satisfies Record<string, readonly string[]>

  export type Kind = keyof typeof FORMATS
  /** Kinds the model may create with artifact_create: every stored kind except `plan`. */
  export type ToolKind = Exclude<Kind, "plan">
  export const KINDS = Object.keys(FORMATS).filter((k) => k !== "plan") as [ToolKind, ...ToolKind[]]

  /** What every artifact tool result carries in its metadata (the app renders and persists from it). */
  export interface Payload {
    id: string
    kind: string
    title: string
    icon?: string
    version: number
    body: string
    body_format: string
    meta: Record<string, unknown>
    /** true when the cloud store has this version; false = the app must persist it. */
    persisted: boolean
    /** Offline update: the version this one was written on top of. */
    base_version?: number
    /** Set when a saved version belongs to an app. Older servers never send it. */
    app_release?: AppRelease
  }

  export interface AppRelease {
    live_version?: number | null
    pending_version?: number | null
    published?: boolean
    can_undo?: boolean
    /** Looked up by the client, for the undo command. */
    slug?: string
  }

  export class StaleVersionError extends Error {
    constructor(
      readonly id: string,
      readonly baseVersion: number,
      readonly currentVersion: number | undefined,
    ) {
      super(
        `Artifact ${id} has changed since version ${baseVersion}` +
          (currentVersion ? ` (it is now at version ${currentVersion})` : "") +
          `. Nothing was saved. Call artifact_read with id "${id}" to get the latest body, apply your change to it, ` +
          `then call artifact_update again with base_version ${currentVersion ?? "set to the version artifact_read returns"}.`,
      )
      this.name = "StaleVersionError"
    }
  }

  export class NotFoundError extends Error {
    constructor(readonly id: string) {
      super(
        `Artifact ${id} was not found, or you don't have access to it. Check the id (it starts with "art_"), ` +
          `or create a new artifact with artifact_create.`,
      )
      this.name = "NotFoundError"
    }
  }

  /** The cloud answered with a request error the model can fix (bad kind/format, too big…). */
  export class RejectedError extends Error {
    constructor(
      readonly status: number,
      message: string,
    ) {
      super(message)
      this.name = "RejectedError"
    }
  }

  export function mintId(): string {
    return `art_${ulid()}`
  }

  export function isKind(kind: string): kind is Kind {
    return Object.prototype.hasOwnProperty.call(FORMATS, kind)
  }

  /** Pick the body format when the model left it out. */
  export function inferFormat(kind: Kind, body: string): string {
    const text = body.trimStart()
    const looksJson = text.startsWith("{") || text.startsWith("[")
    switch (kind) {
      case "doc":
        return looksJson ? FORMATS.doc[0] : "text/markdown"
      case "design":
        return looksJson ? FORMATS.design[0] : "text/html"
      case "page":
        return text.startsWith("<") ? "text/html" : "text/markdown"
      case "diagram":
        return /^(<\?xml|<svg)/i.test(text) ? "image/svg+xml" : "text/vnd.mermaid"
      default:
        return FORMATS[kind][0]
    }
  }

  /** Returns an error message for the model, or undefined when the body/format pair is acceptable. */
  export function validate(kind: Kind, bodyFormat: string, body: string): string | undefined {
    if (kind === 'card' || bodyFormat === ANSWER_BODY_FORMAT || bodyFormat === 'application/vnd.allternit.openui') {
      if (bodyFormat !== ANSWER_BODY_FORMAT) return `New cards require ${ANSWER_BODY_FORMAT}, with a versioned template ID and validated data.`
      const parsed = parseAnswerEnvelope(body)
      if (!parsed.answer) return parsed.problems.join(' ')
    }
    const allowed = FORMATS[kind] as readonly string[]
    if (!allowed.includes(bodyFormat)) {
      return `body_format "${bodyFormat}" isn't valid for kind "${kind}". Use one of: ${allowed.join(", ")}.`
    }
    if (bodyFormat.endsWith("+json")) {
      try {
        JSON.parse(body)
      } catch (error) {
        return `The body must be JSON for ${bodyFormat} (${error instanceof Error ? error.message : "parse error"}). Use the format described in the system prompt.`
      }
    }
    if (kind === "motion" && bodyFormat.endsWith("+json")) {
      const scenes = (JSON.parse(body) as { scenes?: unknown })?.scenes
      if (!Array.isArray(scenes) || scenes.length === 0) {
        return `A motion body needs a non-empty "scenes" array: {"scenes":[{"type","title","duration","props"}]}. Use the format described in the system prompt.`
      }
    }
    if (kind === "ops") {
      const tabs = (JSON.parse(body) as { tabs?: unknown })?.tabs
      if (!Array.isArray(tabs) || tabs.length === 0) {
        return `An ops sheet body needs a non-empty "tabs" array: {"header":{...},"actions":[...],"tabs":[{"id","label","panels":[...]}]}. Use the format described in the system prompt under "Ops sheets".`
      }
    }
    if (bodyFormat === "text/uri-list" && !/^\S+:\/\/\S+|^\//m.test(body.trim())) {
      return `An image artifact's body is the image URL (text/uri-list), not the image data.`
    }
    return undefined
  }

  // ---------------------------------------------------------------- cloud

  export function cloudBase(): string {
    const explicit =
      process.env.ALLTERNIT_CLOUD_API_URL?.trim() || process.env.GIZZI_PLATFORM_API_URL?.trim() || CLOUD_URLS.api
    return explicit.replace(/\/+$/, "")
  }

  async function tokens(): Promise<string[]> {
    if (["1", "true"].includes((process.env.GIZZI_ARTIFACTS_OFFLINE ?? "").toLowerCase())) return []
    const env = [process.env.ALLTERNIT_API_KEY?.trim(), process.env.ALLTERNIT_API_TOKEN?.trim()]
    const stored = await Pairing.load().catch(() => undefined)
    const device = Pairing.tokenUsable(stored) ? stored.deviceToken : undefined
    return [...new Set([...env, device].filter((t): t is string => !!t))]
  }

  const TIMEOUT_MS = 10_000

  /** undefined = no usable cloud (no credential, rejected, missing route, network/server error): go offline. */
  async function cloud(
    method: "GET" | "POST" | "PUT" | "DELETE",
    path: string,
    body: unknown,
    abort?: AbortSignal,
    timeoutMs: number = TIMEOUT_MS,
  ): Promise<{ status: number; json: any } | undefined> {
    const list = await tokens()
    if (list.length === 0) return undefined
    const signal = abort ? AbortSignal.any([abort, AbortSignal.timeout(timeoutMs)]) : AbortSignal.timeout(timeoutMs)
    for (const token of list) {
      let response: Response
      try {
        response = await fetch(`${cloudBase()}${path}`, {
          method,
          headers: {
            Authorization: `Bearer ${token}`,
            Accept: "application/json",
            ...(body === undefined ? {} : { "Content-Type": "application/json" }),
          },
          body: body === undefined ? undefined : JSON.stringify(body),
          signal,
        })
      } catch (error) {
        if (abort?.aborted) throw error
        log.warn("cloud artifacts unreachable; the app will persist", { path, error: String(error) })
        return undefined
      }
      // A stale env token shouldn't hide a good device token: try the next one.
      if (response.status === 401 || response.status === 403) continue
      if (response.status >= 500) {
        log.warn("cloud artifacts error; the app will persist", { path, status: response.status })
        return undefined
      }
      const text = await response.text().catch(() => "")
      let json: any = undefined
      try {
        json = text ? JSON.parse(text) : undefined
      } catch {
        json = { message: text }
      }
      return { status: response.status, json }
    }
    log.info("cloud rejected every artifact credential; the app will persist", { path })
    return undefined
  }

  function errorMessage(json: any, status: number): string {
    return (json && (json.message || json.error || json.detail)) || `HTTP ${status}`
  }

  /** A response that is our route's JSON (not some other server's 404 page). */
  function isArtifact(json: any): boolean {
    return !!json && typeof json === "object" && typeof json.id === "string"
  }

  function fromCloud(json: any, fallback: Partial<Payload>): Payload {
    const v = json.version ?? {}
    return {
      id: json.id,
      kind: json.kind ?? fallback.kind ?? "page",
      title: json.title ?? fallback.title ?? "",
      icon: json.icon ?? fallback.icon,
      version: typeof v.version === "number" ? v.version : (json.current_version ?? fallback.version ?? 1),
      body: typeof v.body === "string" ? v.body : (fallback.body ?? ""),
      body_format: v.body_format ?? fallback.body_format ?? "text/plain",
      meta: v.meta ?? fallback.meta ?? {},
      persisted: true,
    }
  }

  export interface CreateInput {
    kind: Kind
    /** A fixed id (plans: `art_plan_<session id>`). The server's create by id is idempotent. */
    id?: string
    title: string
    body: string
    body_format: string
    icon?: string
    meta?: Record<string, unknown>
    origin?: Record<string, unknown>
    /** The running bot's own identity. Never taken from the model. */
    authorBot?: AuthorBot
  }

  export interface AuthorBot {
    id: string
    name: string
  }

  /** `meta.author_bot` is a label saying which bot wrote a version: only the runtime sets it. */
  function versionMeta(meta: Record<string, unknown> | undefined, bot: AuthorBot | undefined): Record<string, unknown> {
    const { author_bot: _claimed, ...rest } = meta ?? {}
    return bot ? { ...rest, author_bot: { id: bot.id, name: bot.name } } : rest
  }

  export async function create(input: CreateInput, abort?: AbortSignal): Promise<Payload> {
    const invalid = validate(input.kind, input.body_format, input.body)
    if (invalid) throw new RejectedError(422, invalid)
    const id = input.id ?? mintId()
    const meta = versionMeta(input.meta, input.authorBot)
    const local: Payload = {
      id,
      kind: input.kind,
      title: input.title,
      icon: input.icon,
      version: 1,
      body: input.body,
      body_format: input.body_format,
      meta,
      persisted: false,
    }
    const res = await cloud(
      "POST",
      "/api/v2/artifacts",
      {
        id,
        kind: input.kind,
        title: input.title,
        icon: input.icon,
        origin: input.origin ?? {},
        body: input.body,
        body_format: input.body_format,
        meta,
        runtime_version: 2,
      },
      abort,
    )
    if (!res) return local
    if (res.status === 200 || res.status === 201) {
      return isArtifact(res.json) ? fromCloud(res.json, local) : local
    }
    // The route isn't deployed on this cloud yet: the app persists.
    if (res.status === 404 || res.status === 405) return local
    throw new RejectedError(res.status, `The artifact store refused it: ${errorMessage(res.json, res.status)}`)
  }

  export interface UpdateInput {
    id: string
    body: string
    base_version: number
    note?: string
    /** The running bot's own identity. Never taken from the model. */
    authorBot?: AuthorBot
    /** From the transcript when known, so an offline result is complete. */
    known?: Payload
  }

  export async function update(input: UpdateInput, abort?: AbortSignal): Promise<Payload> {
    if (input.known && isKind(input.known.kind)) {
      const invalid = validate(input.known.kind, input.known.body_format, input.body)
      if (invalid) throw new RejectedError(422, invalid)
    }
    // The earlier version's note and author don't carry over.
    const meta = versionMeta(input.known?.meta, input.authorBot)
    delete meta.note
    if (input.note) meta.note = input.note
    const local: Payload = {
      id: input.id,
      kind: input.known?.kind ?? "page",
      title: input.known?.title ?? "",
      icon: input.known?.icon,
      version: input.base_version + 1,
      body: input.body,
      body_format: input.known?.body_format ?? "text/plain",
      meta,
      persisted: false,
      base_version: input.base_version,
    }
    if (input.known && !input.known.persisted && input.known.version !== input.base_version) {
      throw new StaleVersionError(input.id, input.base_version, input.known.version)
    }
    const res = await cloud(
      "POST",
      `/api/v2/artifacts/${encodeURIComponent(input.id)}/versions`,
      {
        base_version: input.base_version,
        body: input.body,
        ...(input.known?.body_format ? { body_format: input.known.body_format } : {}),
        meta,
        author: "assistant",
      },
      abort,
    )
    if (!res) return local
    if (res.status === 200 || res.status === 201) {
      if (!isArtifact(res.json)) return local
      const saved = fromCloud(res.json, local)
      const release = await appRelease(input.id, res.json.app_release, abort)
      return release ? { ...saved, app_release: release } : saved
    }
    if (res.status === 409) {
      const current = typeof res.json?.current_version === "number" ? res.json.current_version : undefined
      throw new StaleVersionError(input.id, input.base_version, current)
    }
    if (res.status === 404 || res.status === 405) {
      // Not in the cloud: either the route isn't deployed or the app hasn't
      // persisted this session's artifact yet. If this session made it, the
      // app persists the new version; otherwise it really doesn't exist.
      if (input.known) return local
      throw new NotFoundError(input.id)
    }
    throw new RejectedError(res.status, `The artifact store refused the update: ${errorMessage(res.json, res.status)}`)
  }

  async function appRelease(id: string, raw: any, abort?: AbortSignal): Promise<AppRelease | undefined> {
    if (!raw || typeof raw !== "object") return undefined
    if (!raw.published || !raw.can_undo) return raw
    // The save already succeeded: a failed lookup only drops the undo hint.
    const res = await cloud("GET", `/api/v2/artifacts/${encodeURIComponent(id)}/app`, undefined, abort).catch(() => undefined)
    const slug = res?.json?.app?.slug
    return typeof slug === "string" && /^[a-z][a-z0-9]{0,15}$/.test(slug) ? { ...raw, slug } : raw
  }

  export const MAX_PLAN_BODY = 100_000

  export function planId(sessionID: string): string {
    return `art_plan_${sessionID}`
  }

  /**
   * Saves a plan as the one plan artifact of this chat (`art_plan_<sessionID>`,
   * kind plan, Markdown body). A changed body appends a version of the same
   * artifact; an unchanged body adds nothing. Never throws: offline, no account,
   * an old server that does not know kind `plan`, or any refusal gives
   * `persisted: false`, and the caller still carries the body.
   */
  export async function savePlan(
    input: { sessionID: string; title: string; body: string; origin?: Record<string, unknown>; authorBot?: AuthorBot },
    abort?: AbortSignal,
  ): Promise<Payload> {
    const id = planId(input.sessionID)
    const body = input.body.slice(0, MAX_PLAN_BODY)
    const title = input.title.trim() || "Plan"
    const local: Payload = {
      id,
      kind: "plan",
      title,
      version: 1,
      body,
      body_format: "text/markdown",
      meta: versionMeta(undefined, input.authorBot),
      persisted: false,
    }
    try {
      const existing = await read({ id }, abort).catch((error) => {
        if (error instanceof NotFoundError) return undefined
        throw error
      })
      if (existing && existing.persisted) {
        if (existing.body === body) return existing
        return await update(
          { id, body, base_version: existing.version, authorBot: input.authorBot, known: { ...existing, kind: "plan", body_format: "text/markdown" } },
          abort,
        )
      }
      return await create(
        {
          kind: "plan",
          id,
          title,
          body,
          body_format: "text/markdown",
          authorBot: input.authorBot,
          origin: { surface: "gizzi", session_id: input.sessionID, ...(input.origin ?? {}) },
        },
        abort,
      )
    } catch (error) {
      if (abort?.aborted) throw error
      log.warn("plan not saved to the account; the question carries it", { id, error: String(error) })
      return local
    }
  }

  export async function read(
    input: { id: string; version?: number; known?: Payload },
    abort?: AbortSignal,
  ): Promise<Payload> {
    const path = input.version
      ? `/api/v2/artifacts/${encodeURIComponent(input.id)}/versions/${input.version}`
      : `/api/v2/artifacts/${encodeURIComponent(input.id)}`
    const res = await cloud("GET", path, undefined, abort)
    if (res && res.status === 200) {
      if (input.version) {
        // The version route returns just the version; title/kind come from the transcript when known.
        const v = res.json ?? {}
        return {
          id: input.id,
          kind: input.known?.kind ?? "page",
          title: input.known?.title ?? "",
          icon: input.known?.icon,
          version: typeof v.version === "number" ? v.version : input.version,
          body: typeof v.body === "string" ? v.body : "",
          body_format: v.body_format ?? input.known?.body_format ?? "text/plain",
          meta: v.meta ?? {},
          persisted: true,
        }
      }
      if (isArtifact(res.json)) return fromCloud(res.json, {})
    }
    if (res && res.status !== 404 && res.status !== 405 && res.status !== 200) {
      throw new RejectedError(res.status, `The artifact store refused the read: ${errorMessage(res.json, res.status)}`)
    }
    if (input.known && (!input.version || input.version === input.known.version)) return input.known
    throw new NotFoundError(input.id)
  }

  // ----------------------------------------------------------- manage (list, delete, share, comment, storage)

  /** These need the cloud store: no offline fallback. */
  async function must(method: "GET" | "POST" | "PUT" | "DELETE", path: string, body: unknown, what: string, abort?: AbortSignal) {
    const res = await cloud(method, path, body, abort)
    if (!res) throw new Error(`Can't ${what}: no Allternit account is connected here (sign in or pair this device).`)
    if (res.status === 404) throw new Error(`Can't ${what}: not found, or you don't have access.`)
    if (res.status >= 400) throw new RejectedError(res.status, `Can't ${what}: ${errorMessage(res.json, res.status)}`)
    return res.json
  }
  const enc = encodeURIComponent

  export interface ListItem {
    id: string
    kind: string
    title: string
    updated_at?: string
    current_version?: number
    visibility?: string
    my_access?: string
  }

  export async function list(
    q: { kind?: string; q?: string; scope?: "mine" | "shared" | "all"; limit?: number; cursor?: string },
    abort?: AbortSignal,
  ): Promise<{ items: ListItem[]; next_cursor: string | null }> {
    const params = new URLSearchParams()
    for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== "") params.set(k, String(v))
    const json = await must("GET", `/api/v2/artifacts?${params}`, undefined, "list artifacts", abort)
    return { items: Array.isArray(json?.items) ? json.items : [], next_cursor: json?.next_cursor ?? null }
  }

  export async function remove(id: string, abort?: AbortSignal): Promise<void> {
    await must("DELETE", `/api/v2/artifacts/${enc(id)}`, undefined, "delete the artifact", abort)
  }

  export async function sharing(id: string, abort?: AbortSignal): Promise<any> {
    return must("GET", `/api/v2/artifacts/${enc(id)}/sharing`, undefined, "read sharing", abort)
  }

  export async function setSharing(
    id: string,
    input: { visibility: string; shares: Array<{ principal_type: string; principal_id: string; level: string }> },
    abort?: AbortSignal,
  ): Promise<any> {
    return must("PUT", `/api/v2/artifacts/${enc(id)}/sharing`, input, "change sharing", abort)
  }

  export async function comments(id: string, abort?: AbortSignal): Promise<any[]> {
    const json = await must("GET", `/api/v2/artifacts/${enc(id)}/comments`, undefined, "read comments", abort)
    return Array.isArray(json?.items) ? json.items : Array.isArray(json) ? json : []
  }

  export async function comment(
    id: string,
    input: { body: string; parent_id?: string; anchor?: CommentAnchor; agent_name?: string },
    abort?: AbortSignal,
  ): Promise<any> {
    return must("POST", `/api/v2/artifacts/${enc(id)}/comments`, input, "post the comment", abort)
  }

  // ----------------------------------------------------------- agent watch (presence + suggestions)

  /**
   * Where an agent is working: a doc block (0-based index), a sheet cell, or
   * an artboard of a design canvas. An artboard anchor is also the agent's
   * claim on that frame (SPEC-agent-canvas-2026-10-20).
   */
  export type Anchor =
    | { kind: "block"; block: number }
    | { kind: "cell"; sheet: string | null; address: string }
    | { kind: "artboard"; artboard: string }

  /** A design canvas layer (allternit-ai design-canvas.ts CanvasLayer), sent verbatim. */
  export interface CanvasLayer {
    id: string
    type: string
    name?: string
    artboard: string | null
    x?: number
    y?: number
    w?: number
    h?: number
    rotation?: number
    props?: Record<string, unknown>
    asset?: Record<string, unknown>
    [key: string]: unknown
  }

  /** The artboard fields an artboard change may patch. */
  export interface FramePatch {
    fill?: string
    w?: number
    h?: number
    props?: Record<string, unknown>
  }

  /**
   * A generated slider on an artboard change (SPEC-agent-canvas-phase2 §2):
   * the user tunes one value instead of the agent guessing it. `layer` is a
   * layer id in the change (null = the artboard); `prop` is a key in that
   * layer's props, or x/y/w/h; a `frame.` prefix targets the artboard's props.
   */
  export type Control =
    | { id: string; label: string; type: "range"; layer: string | null; prop: string; min: number; max: number; step?: number; value: number }
    | { id: string; label: string; type: "color"; layer: string | null; prop: string; value: string }
    | { id: string; label: string; type: "select"; layer: string | null; prop: string; options: string[]; value: string }

  /**
   * A comment anchor (allternit-ai ask.ts EditorAnchor). On a Design canvas a
   * pin is `{kind:"element", shapeId, artboard?, label?}`; `shapeId ===
   * artboard` pins the frame itself.
   */
  export type CommentAnchor = { kind: "text" | "cell" | "slide" | "element"; [key: string]: unknown }

  /**
   * One suggested change (SPEC-agent-watch §Change shapes). `text` replaces the
   * first `find` in block `block` (null = the whole doc, block by block);
   * `block` replaces / inserts after / deletes a block from markdown; `cell`
   * sets one sheet cell (a value starting with "=" is a formula).
   */
  export type Change =
    | { kind: "text"; block: number | null; find: string; replace: string }
    | { kind: "block"; op: "replace" | "insert_after" | "delete"; block: number; markdown?: string }
    | { kind: "cell"; sheet: string | null; address: string; value: string }
    | {
        kind: "artboard"
        artboard: string
        name?: string
        frame?: FramePatch
        /** The artboard's full new layer list, stacking order. */
        layers: CanvasLayer[]
        /** What it replaces, as the agent read it. */
        before: { frame?: FramePatch; layers: CanvasLayer[] }
        /** Up to 12 sliders the user can move before keeping the change. */
        controls?: Control[]
      }

  export interface Suggestion {
    id: string
    artifact_id: string
    base_version: number
    agent_name: string
    session_id: string | null
    change: Change
    reason: string | null
    cost_usd: number | null
    status: "pending" | "accepted" | "rejected" | "stale"
    created_at: string
    resolved_at: string | null
  }

  /** The location a change points at, used as the agent cursor's anchor. */
  export function anchorOf(change: Change | undefined): Anchor | undefined {
    if (!change) return undefined
    if (change.kind === "cell") return { kind: "cell", sheet: change.sheet ?? null, address: change.address }
    if (change.kind === "artboard") return { kind: "artboard", artboard: change.artboard }
    if (typeof change.block === "number") return { kind: "block", block: change.block }
    return undefined
  }

  export interface AgentPresence {
    name: string
    session_id?: string
    task?: string
    anchor?: Anchor
    cost_usd?: number
  }

  /** Heartbeats are best effort: a short timeout, and the caller never awaits them. */
  export const PRESENCE_TIMEOUT_MS = 2_500

  /**
   * Show the agent in the artifact's presence stack (and its cursor at
   * `anchor`). Never throws and never rejects; resolves false when nothing was
   * recorded. GIZZI_ARTIFACT_PRESENCE=0 turns heartbeats off.
   */
  export async function presence(
    id: string,
    state: "viewing" | "editing" | "left",
    agent: AgentPresence,
  ): Promise<boolean> {
    try {
      if (["0", "false", "off"].includes((process.env.GIZZI_ARTIFACT_PRESENCE ?? "").toLowerCase())) return false
      const body = {
        state,
        agent: {
          name: agent.name.slice(0, 100),
          ...(agent.session_id ? { session_id: agent.session_id } : {}),
          ...(agent.task ? { task: agent.task.slice(0, 200) } : {}),
          ...(agent.anchor ? { anchor: agent.anchor } : {}),
          ...(typeof agent.cost_usd === "number" && Number.isFinite(agent.cost_usd) ? { cost_usd: agent.cost_usd } : {}),
        },
      }
      const res = await cloud("POST", `/api/v2/artifacts/${enc(id)}/presence`, body, undefined, PRESENCE_TIMEOUT_MS)
      return !!res && res.status < 300
    } catch (error) {
      log.debug("artifact presence heartbeat failed", { id, error: String(error) })
      return false
    }
  }

  /** Another live agent session holds the artboard (409 `artboard_claimed`). */
  export class ClaimedError extends Error {
    constructor(
      readonly frame: string,
      readonly holder: { name: string; session_id: string | null },
    ) {
      super(`${frame} is being worked on by ${holder.name}; pick another frame or wait.`)
      this.name = "ClaimedError"
    }
  }

  function claimedError(json: any, frame: string): ClaimedError | undefined {
    if (json?.error !== "artboard_claimed" && json?.code !== "artboard_claimed") return undefined
    const name = typeof json.holder?.name === "string" && json.holder.name ? json.holder.name : "another agent"
    return new ClaimedError(frame, { name, session_id: json.holder?.session_id ?? null })
  }

  /**
   * Claim an artboard of a design canvas: an agent heartbeat whose anchor is
   * the artboard. The claim lasts while heartbeats keep coming (45 s TTL).
   * Throws ClaimedError when another agent session holds it, and an error
   * when there is no cloud account (claims need the store).
   */
  export async function claim(
    id: string,
    agent: AgentPresence & { anchor: { kind: "artboard"; artboard: string } },
    frame: string,
    abort?: AbortSignal,
  ): Promise<void> {
    const body = {
      state: "editing",
      agent: {
        name: agent.name.slice(0, 100),
        ...(agent.session_id ? { session_id: agent.session_id } : {}),
        ...(agent.task ? { task: agent.task.slice(0, 200) } : {}),
        anchor: agent.anchor,
        ...(typeof agent.cost_usd === "number" && Number.isFinite(agent.cost_usd) ? { cost_usd: agent.cost_usd } : {}),
      },
    }
    const res = await cloud("POST", `/api/v2/artifacts/${enc(id)}/presence`, body, abort, PRESENCE_TIMEOUT_MS * 2)
    if (!res) {
      throw new Error(
        `Can't claim ${frame}: claims need the user's Allternit account, and none is signed in here or the cloud isn't reachable. ` +
          `Without a claim, artifact_suggest still works; the cloud refuses it if another agent holds the frame.`,
      )
    }
    if (res.status === 409) throw claimedError(res.json, frame) ?? new RejectedError(409, `Can't claim ${frame}: ${errorMessage(res.json, 409)}`)
    if (res.status === 404) throw new NotFoundError(id)
    if (res.status >= 400) throw new RejectedError(res.status, `Can't claim ${frame}: ${errorMessage(res.json, res.status)}`)
  }

  /** Pending suggestions on an artifact; undefined when the store can't say (offline, older cloud). Never throws. */
  export async function pendingSuggestions(id: string, abort?: AbortSignal): Promise<Suggestion[] | undefined> {
    try {
      const res = await cloud("GET", `/api/v2/artifacts/${enc(id)}/suggestions?status=pending`, undefined, abort, PRESENCE_TIMEOUT_MS)
      if (!res || res.status !== 200 || !Array.isArray(res.json?.items)) return undefined
      return res.json.items
    } catch (error) {
      if (abort?.aborted) throw error
      return undefined
    }
  }

  export class SuggestUnavailableError extends Error {
    constructor(why: string) {
      super(
        `Can't suggest edits: ${why}. Suggestions need the user's Allternit account. ` +
          `Use artifact_update to save the change directly instead.`,
      )
      this.name = "SuggestUnavailableError"
    }
  }

  export interface SuggestInput {
    base_version: number
    agent_name: string
    session_id?: string
    cost_usd?: number
    changes: Array<{ change: Change; reason?: string }>
  }

  /** POST pending suggestions for the user to review. Needs the cloud store (no offline fallback). */
  export async function suggest(id: string, input: SuggestInput, abort?: AbortSignal): Promise<Suggestion[]> {
    const res = await cloud("POST", `/api/v2/artifacts/${enc(id)}/suggestions`, input, abort)
    if (!res) throw new SuggestUnavailableError("no Allternit account is signed in here (sign in or pair this device)")
    if (res.status === 405) throw new SuggestUnavailableError("this Allternit cloud doesn't support suggestions yet")
    if (res.status === 404) {
      // Our route's JSON 404 means the artifact; anything else means the route isn't there.
      // (A plain-text 404 parses to `{message}`, so look for the store's `code`/`error`.)
      if (res.json && typeof res.json === "object" && (res.json.code || res.json.error)) {
        throw new NotFoundError(id)
      }
      throw new SuggestUnavailableError("this Allternit cloud doesn't support suggestions yet")
    }
    if (res.status === 409) {
      const frame = input.changes.find((c) => c.change.kind === "artboard")?.change as { name?: string; artboard: string } | undefined
      const claimed = claimedError(res.json, frame?.name || frame?.artboard || "That frame")
      if (claimed) throw claimed
      const current = typeof res.json?.current_version === "number" ? res.json.current_version : undefined
      throw new StaleVersionError(id, input.base_version, current)
    }
    if (res.status >= 400) {
      throw new RejectedError(res.status, `The artifact store refused the suggestions: ${errorMessage(res.json, res.status)}`)
    }
    return Array.isArray(res.json?.items) ? res.json.items : []
  }

  export async function storageList(id: string, scope: "personal" | "shared", prefix: string | undefined, abort?: AbortSignal): Promise<any> {
    const params = new URLSearchParams({ scope, ...(prefix ? { prefix } : {}) })
    return must("GET", `/api/v2/artifact-runtime/${enc(id)}/storage?${params}`, undefined, "list stored data", abort)
  }

  export async function storageGet(id: string, scope: "personal" | "shared", key: string, abort?: AbortSignal): Promise<any> {
    return must("GET", `/api/v2/artifact-runtime/${enc(id)}/storage/${enc(key)}?scope=${scope}`, undefined, "read stored data", abort)
  }

  export async function storageSet(id: string, scope: "personal" | "shared", key: string, value: string, abort?: AbortSignal): Promise<any> {
    return must("PUT", `/api/v2/artifact-runtime/${enc(id)}/storage/${enc(key)}?scope=${scope}`, { value }, "save data", abort)
  }

  export async function storageDelete(id: string, scope: "personal" | "shared", key: string, abort?: AbortSignal): Promise<void> {
    await must("DELETE", `/api/v2/artifact-runtime/${enc(id)}/storage/${enc(key)}?scope=${scope}`, undefined, "delete stored data", abort)
  }

  // ----------------------------------------------------------- transcript

  const TOOL_IDS = new Set(["artifact_create", "artifact_update", "artifact_read"])

  /** The newest version of an artifact this session's tool calls produced or read. */
  export function fromTranscript(messages: MessageV2.WithParts[] | undefined, id: string): Payload | undefined {
    let found: Payload | undefined
    for (const message of messages ?? []) {
      for (const part of message.parts ?? []) {
        if (part.type !== "tool" || !TOOL_IDS.has(part.tool) || part.state.status !== "completed") continue
        const artifact = part.state.metadata?.artifact as Payload | undefined
        if (!artifact || artifact.id !== id || typeof artifact.body !== "string") continue
        if (!found || artifact.version >= found.version) found = artifact
      }
    }
    return found
  }
}
