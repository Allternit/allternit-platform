/** Managed Interpret only: no local runtime, provider keys, content logging or automatic paid retries. */
import { cloudInferenceToken, cloudOrigin } from "@/runtime/providers/discovery/allternit-cloud"
import { randomUUID } from "node:crypto"
import { readFile } from "node:fs/promises"
import path from "node:path"
import os from "node:os"
import type { Failure, Session, CreateSession, AddContext, Context, CreateTurn, Turn, Capabilities } from "./wire"
export { LIMITS } from "./wire"
export type * from "./wire"

export class InterpretFailure extends Error {
  constructor(public failure: Failure) { super(failure.message) }
}
export function fail(code: Failure["code"], message: string): never {
  throw new InterpretFailure({ code, message, requestId: randomUUID(), retryable: false })
}
export function id(value: string): string {
  if (!/^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(value)) fail("invalid-request", "Use a UUID from the session, context or turn response.")
  return value
}
async function token(): Promise<string> {
  // Existing account session first. Never read provider credentials.
  try {
    const dir = process.env.GIZZI_CONFIG_DIR ?? path.join(os.homedir(), ".config", "gizzi-code")
    const session = JSON.parse(await readFile(path.join(dir, "session.json"), "utf8"))
    if (typeof session.accessToken === "string" && session.accessToken) return session.accessToken
  } catch {}
  const value = await cloudInferenceToken()
  if (value && !value.startsWith("alt_")) return value
  return fail("unauthorized", "Sign in with gizzi login. Interpret needs your Allternit account or an inference-scoped token.")
}
export function apiBase(): string {
  const url = new URL(cloudOrigin())
  if (url.protocol !== "https:" || url.hostname !== "api.allternit.com" || url.username || url.password || url.port)
    fail("invalid-request", "Interpret uses https://api.allternit.com. Check your existing cloud URL configuration.")
  return "https://api.allternit.com/api/v1"
}
/** Keep platform cancellation reasons intact through fetch and body decoding. */
export function isAbortFailure(error: unknown): boolean {
  const name = (error as { name?: string } | null)?.name
  return name === "AbortError" || name === "TimeoutError"
}
const responseSignals = new WeakMap<Response, AbortSignal>()
function rethrowCancellation(error: unknown, signal?: AbortSignal): void {
  signal?.throwIfAborted()
  if (isAbortFailure(error)) throw error
}
export type InterpretUploadTracking = { sessionId: string; role: "capture" | "derivative" }
export async function raw(method: string, route: string, body?: unknown, options: { key?: string; revision?: number; signal?: AbortSignal; interpretUpload?: InterpretUploadTracking } = {}): Promise<Response> {
  const deadline = AbortSignal.timeout(method === "POST" ? 190_000 : 30_000)
  const signal = options.signal ? AbortSignal.any([options.signal, deadline]) : deadline
  signal.throwIfAborted()
  const bearer = await token()
  signal.throwIfAborted()
  const json = body === undefined ? undefined : JSON.stringify(body)
  if (json && Buffer.byteLength(json) > 65536) fail("invalid-request", "Request exceeds the 64 KiB JSON limit.")
  if (options.key) id(options.key)
  const base = apiBase()
  const uploadHeaders: Record<string, string> = {}
  if (options.interpretUpload) {
    if (method !== "POST" || route !== "/files/uploads") fail("invalid-request", "Interpret upload tracking is only valid on upload creation.")
    const { sessionId, role } = options.interpretUpload
    id(sessionId)
    if (role !== "capture" && role !== "derivative") fail("invalid-request", "Unknown Interpret upload role.")
    uploadHeaders["X-Allternit-Interpret-Session"] = sessionId
    uploadHeaders["X-Allternit-Interpret-Role"] = role
  }
  let response: Response
  try {
    response = await fetch(`${base}${route}`, {
      method, redirect: "error", cache: "no-store",
      headers: { Authorization: `Bearer ${bearer}`, Accept: "application/json",
        ...uploadHeaders,
        ...(json === undefined ? {} : { "Content-Type": "application/json" }),
        ...(method === "POST" ? { "Idempotency-Key": options.key ?? randomUUID() } : {}),
        ...(options.revision === undefined ? {} : { "If-Match": String(options.revision) }),
      }, body: json, signal,
    })
  } catch (error) {
    rethrowCancellation(error, signal)
    return fail(method === "POST" ? "outcome-unknown" : "provider-unavailable",
      method === "POST" ? "Request outcome is unknown. Recover using the same idempotency key and payload; do not start a fresh paid turn." : "Cannot reach Interpret. Check your connection and account sign-in.")
  }
  responseSignals.set(response, signal)
  if (!response.ok) {
    const error = await boundedJson(response).catch((error) => {
      rethrowCancellation(error, signal)
      return undefined
    }) as Failure | undefined
    if (error?.code && typeof error.requestId === "string") throw new InterpretFailure(error)
    fail(response.status === 401 ? "unauthorized" : response.status === 404 ? "not-found" : "provider-unavailable",
      response.status === 404 ? "Interpret route or resource is unavailable on this deployment." : `Interpret request failed (HTTP ${response.status}). Check sign-in and service readiness.`)
  }
  return response
}
export async function boundedBytes(response: Response, maximum: number): Promise<Buffer> {
  const reader = response.body?.getReader()
  if (!reader) return Buffer.alloc(0)
  const chunks: Uint8Array[] = []
  let size = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.byteLength
      if (size > maximum) fail("media-too-large", "Response exceeds the bounded download size.")
      chunks.push(value)
    }
  } catch (error) {
    rethrowCancellation(error, responseSignals.get(response))
    throw error
  } finally { await reader.cancel().catch(() => {}) }
  return Buffer.concat(chunks)
}
async function boundedJson(response: Response): Promise<unknown> {
  return JSON.parse((await boundedBytes(response, 1048576)).toString("utf8"))
}
export async function request<T>(method: string, route: string, body?: unknown, options?: Parameters<typeof raw>[3]): Promise<T> {
  const response = await raw(method, route, body, options)
  if (response.status === 204) return undefined as T
  try { return await boundedJson(response) as T }
  catch (error) {
    rethrowCancellation(error, responseSignals.get(response))
    return fail(method === "POST" ? "outcome-unknown" : "provider-protocol-error",
      method === "POST" ? "Server response could not be decoded. Preserve this key and recover the existing operation; do not create a new paid request." : "Interpret returned an invalid or oversized response.")
  }
}
const sessionRoute = (sid: string) => `/interpret/sessions/${id(sid)}`
export const interpret = {
  capabilities: (signal?: AbortSignal) => request<Capabilities>("GET", "/interpret/capabilities", undefined, { signal }),
  session: (sid: string, signal?: AbortSignal) => request<Session>("GET", sessionRoute(sid), undefined, { signal }),
  create: (body: CreateSession, key?: string) => request<Session>("POST", "/interpret/sessions", body, { key }),
  attach: (sid: string, body: AddContext, revision: number, key?: string) => request<Context>("POST", `${sessionRoute(sid)}/contexts`, body, { revision, key }),
  turn: (sid: string, body: CreateTurn, key?: string, signal?: AbortSignal) => request<Turn>("POST", `${sessionRoute(sid)}/turns`, body, { key, signal }),
  getTurn: (sid: string, tid: string, signal?: AbortSignal) => request<Turn>("GET", `${sessionRoute(sid)}/turns/${id(tid)}`, undefined, { signal }),
  route: sessionRoute,
}
