/**
 * Async tools contract (handoffs/async-tools-2026-12-10/PLAN.md §3, C2-C6, C9).
 *
 * Shared by both engines (runtime and TUI, DD11). Pure: imports only zod.
 * C1 (stored ToolPart.async, User.async, User.placeAfter) lives in
 * runtime/session/message-v2.ts; C4 (model-facing text) in ./text.ts.
 */
import z from "zod/v4"

export namespace AsyncToolsContract {
  // ---------------------------------------------------------------------------
  // Shared enums
  // ---------------------------------------------------------------------------

  /** How a call became async (DD5). */
  export const Policy = z.enum(["explicit", "auto", "always"])
  export type Policy = z.infer<typeof Policy>

  /** Life of an async call (C1 `phase`). */
  export const Phase = z.enum(["running", "completed", "failed"])
  export type Phase = z.infer<typeof Phase>

  /** How an async call ended (C1 `ended`). */
  export const Ended = z.enum(["finished", "cancelled", "deadline", "interrupted", "error"])
  export type Ended = z.infer<typeof Ended>

  /** Status of one result, as sent on the Claude wire (`tool_result.status`). */
  export const ResultStatus = z.enum(["running", "completed", "failed"])
  export type ResultStatus = z.infer<typeof ResultStatus>

  /** Engine mode for a model/route (DD7, DD13). */
  export type Mode = "native" | "emulated" | "off"

  /** Name of the tool Claude calls to wait for results (native: `wait_20261101`). */
  export const WAIT_TOOL_NAME = "wait"
  export const WAIT_TOOL_TYPE = "wait_20261101"
  /** `max_wait_seconds` limits on the native wait tool. */
  export const MAX_WAIT_SECONDS_MIN = 1
  export const MAX_WAIT_SECONDS_MAX = 86400

  // ---------------------------------------------------------------------------
  // C2. Model-message tag: providerOptions.gizzi.async on tool-result parts
  // ---------------------------------------------------------------------------

  export const PROVIDER_OPTIONS_KEY = "gizzi"

  export const ResultTag = z.object({
    kind: z.enum(["first", "late"]),
    status: ResultStatus,
  })
  export type ResultTag = z.infer<typeof ResultTag>

  /** `providerOptions` value carrying a C2 tag. */
  export type TaggedProviderOptions = { [PROVIDER_OPTIONS_KEY]: { async: ResultTag } }

  export function tag(tag: ResultTag): TaggedProviderOptions {
    return { [PROVIDER_OPTIONS_KEY]: { async: tag } }
  }

  /** Reads a C2 tag from a part's providerOptions; undefined when absent or malformed. */
  export function readTag(providerOptions: unknown): ResultTag | undefined {
    if (!providerOptions || typeof providerOptions !== "object") return undefined
    const ns = (providerOptions as Record<string, unknown>)[PROVIDER_OPTIONS_KEY]
    if (!ns || typeof ns !== "object") return undefined
    const parsed = ResultTag.safeParse((ns as Record<string, unknown>).async)
    return parsed.success ? parsed.data : undefined
  }

  // ---------------------------------------------------------------------------
  // C3. Wire header (internal only; the fetch wrapper strips it before the network)
  // ---------------------------------------------------------------------------

  export const HEADER = "x-gizzi-async"

  /**
   * One entry per tagged tool_result block in the request body:
   * `[toolUseId, ordinal, status]`. `ordinal` is the 0-based position of the
   * block among the body's tool_result blocks with that tool_use_id, in body
   * order (0 = the first result).
   */
  export type HeaderResult = [toolUseId: string, ordinal: number, status: ResultStatus]

  export type Header = {
    v: 1
    /**
     * Present when the request declares the wait tool (replaced by `wait_20261101` on the wire).
     * `maxWaitSeconds` is optional on the wire too (make-tool-calls-async, "The wait tool's fields").
     */
    wait?: { maxWaitSeconds?: number }
    results: HeaderResult[]
  }

  const HeaderSchema = z.object({
    v: z.literal(1),
    wait: z
      .object({
        maxWaitSeconds: z.number().int().min(MAX_WAIT_SECONDS_MIN).max(MAX_WAIT_SECONDS_MAX).optional(),
      })
      .optional(),
    results: z.array(z.tuple([z.string().min(1), z.number().int().min(0), ResultStatus])),
  })

  export function encodeHeader(header: Header): string {
    return Buffer.from(JSON.stringify(header), "utf8").toString("base64")
  }

  /** Decodes a C3 header value; undefined when missing, not base64 JSON, or not v1. */
  export function decodeHeader(value: string | null | undefined): Header | undefined {
    if (!value) return undefined
    try {
      const json = JSON.parse(Buffer.from(value, "base64").toString("utf8"))
      const parsed = HeaderSchema.safeParse(json)
      return parsed.success ? (parsed.data as Header) : undefined
    } catch {
      return undefined
    }
  }

  // ---------------------------------------------------------------------------
  // C5. Bus/SSE events
  // ---------------------------------------------------------------------------

  export const TOOL_ASYNC_UPDATED = "tool.async.updated"

  /** Payload of `tool.async.updated`. */
  export const ToolAsyncUpdated = z.object({
    sessionID: z.string(),
    messageID: z.string(),
    partID: z.string(),
    callID: z.string(),
    tool: z.string(),
    ref: z.string(),
    phase: Phase,
    /** Set once the call has ended (phase completed/failed); relays map it to `reason`. */
    ended: Ended.optional(),
    result: z
      .object({
        seq: z.number().int(),
        status: ResultStatus,
        output: z.string(),
      })
      .optional(),
  })
  export type ToolAsyncUpdated = z.infer<typeof ToolAsyncUpdated>

  /** `session.status` busy phase while the turn is held open for running calls (DD6). */
  export const WAITING_PHASE = "waiting"

  /** One entry of `session.status` busy `waitingOn`. `since` is epoch ms. */
  export const WaitingOn = z.object({
    callID: z.string(),
    tool: z.string(),
    ref: z.string(),
    since: z.number(),
  })
  export type WaitingOn = z.infer<typeof WaitingOn>

  // ---------------------------------------------------------------------------
  // C6. HTTP routes (types only)
  // ---------------------------------------------------------------------------

  /** gizzi: `GET /session/:id/tool-calls?status=running` */
  export const ROUTE_LIST = "/session/:id/tool-calls"
  /** gizzi: `POST /session/:id/tool-calls/:callID/cancel` -> 200 updated part, 404 unknown, 409 not running. */
  export const ROUTE_CANCEL = "/session/:id/tool-calls/:callID/cancel"
  /** allternit-api (beta and selfhost routes), proxying to gizzi ROUTE_CANCEL. */
  export const API_ROUTE_CANCEL = "/api/v1/sessions/:id/tool-calls/:callID/cancel"

  export type ListToolCallsQuery = { status?: "running" }
  export type CancelToolCallBody = { reason?: string }
  /** 200 body of ROUTE_CANCEL is the updated ToolPart (MessageV2.ToolPart). 404 / 409 carry this. */
  export type CancelToolCallError = { error: "unknown_call" | "not_running"; message: string }
  export const CANCEL_STATUS = { ok: 200, unknown: 404, notRunning: 409 } as const

  // ---------------------------------------------------------------------------
  // C9. Config
  // ---------------------------------------------------------------------------

  export type Config = {
    enabled: boolean
    /** An eligible tool still running after this many seconds gets a running result (DD5 auto). */
    autoAfterSeconds: number
    /** `max_wait_seconds` on the wait tool. */
    maxWaitSeconds: number
    /** Deadline for one async call; ends it with a failed result. */
    maxCallMinutes: number
    /** Cache pre-warm during long waits (E-2: on, 60-min cap). */
    prewarm: { enabled: boolean; maxMinutes: number }
  }

  export const DEFAULTS: Config = {
    enabled: true,
    autoAfterSeconds: 15,
    maxWaitSeconds: 600,
    maxCallMinutes: 120,
    prewarm: { enabled: true, maxMinutes: 60 },
  }

  /** Config-file shape (`asyncTools`, global and per agent): every field optional. */
  export const ConfigSchema = z
    .object({
      enabled: z.boolean().optional().describe("Run slow tool calls async (default: true)"),
      autoAfterSeconds: z
        .number()
        .int()
        .min(1)
        .optional()
        .describe("Answer an eligible tool with a running result after this many seconds (default: 15)"),
      maxWaitSeconds: z
        .number()
        .int()
        .min(MAX_WAIT_SECONDS_MIN)
        .max(MAX_WAIT_SECONDS_MAX)
        .optional()
        .describe("Longest the model's wait call is held, in seconds (default: 600)"),
      maxCallMinutes: z
        .number()
        .int()
        .min(1)
        .optional()
        .describe("Deadline for one async call, in minutes (default: 120)"),
      prewarm: z
        .object({
          enabled: z.boolean().optional().describe("Keep the prompt cache warm during long waits (default: true)"),
          maxMinutes: z
            .number()
            .int()
            .min(0)
            .optional()
            .describe("Stop pre-warming after this many minutes of one wait (default: 60)"),
        })
        .optional(),
    })
    .describe("Async tool calls: slow tools keep running while the model goes on")
  export type ConfigInput = z.infer<typeof ConfigSchema>

  /** Defaults <- global config <- agent override. */
  export function resolveConfig(global?: ConfigInput, agent?: ConfigInput): Config {
    return {
      enabled: agent?.enabled ?? global?.enabled ?? DEFAULTS.enabled,
      autoAfterSeconds: agent?.autoAfterSeconds ?? global?.autoAfterSeconds ?? DEFAULTS.autoAfterSeconds,
      maxWaitSeconds: agent?.maxWaitSeconds ?? global?.maxWaitSeconds ?? DEFAULTS.maxWaitSeconds,
      maxCallMinutes: agent?.maxCallMinutes ?? global?.maxCallMinutes ?? DEFAULTS.maxCallMinutes,
      prewarm: {
        enabled: agent?.prewarm?.enabled ?? global?.prewarm?.enabled ?? DEFAULTS.prewarm.enabled,
        maxMinutes: agent?.prewarm?.maxMinutes ?? global?.prewarm?.maxMinutes ?? DEFAULTS.prewarm.maxMinutes,
      },
    }
  }
}
