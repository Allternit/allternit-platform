import { BusEvent } from "@/shared/bus/bus-event"
import z from "zod/v4"
import { NamedError } from "@allternit/gizzi-util/error.js"
import { APICallError, convertToModelMessages, LoadAPIKeyError, type ModelMessage, type UIMessage } from "ai"
import { Identifier } from "@/shared/id/id"
import { LSP } from "@/runtime/integrations/lsp"
import { Snapshot } from "@/runtime/session/snapshot"
import { fn } from "@/shared/util/fn"
import { fenceUntrusted, type FenceSource } from "@/runtime/tools/guard/untrusted"
import { Database, eq, desc, inArray } from "@/runtime/session/storage/db"
import { MessageTable, PartTable } from "@/runtime/session/session.sql"
import { ProviderTransform } from "@/runtime/providers/adapters/transform"
import { STATUS_CODES } from "http"
import { Storage } from "@/runtime/session/storage/storage"
import { ProviderError } from "@/runtime/providers/error"
import { iife } from "@/shared/util/iife"
import { type SystemError } from "bun"
import type { Provider } from "@/runtime/providers/provider"
import { Log } from "@/shared/util/log"
import { BotTurnInfo } from "@/runtime/bots/bot-turn"
import { AsyncToolsText } from "@/shared/async-tools/text"
import { AsyncToolsRules } from "@/shared/async-tools/rules"
import { AsyncToolsContract } from "@/shared/async-tools/contract"
import { AsyncPlacement } from "@/runtime/session/async/placement"
import { createHash } from "node:crypto"

const log = Log.create({ service: "message-v2" })

export namespace MessageV2 {
  export const OutputLengthError = NamedError.create("MessageOutputLengthError", z.object({}))
  export const AbortedError = NamedError.create("MessageAbortedError", z.object({ message: z.string() }))
  export const StructuredOutputError = NamedError.create(
    "StructuredOutputError",
    z.object({
      message: z.string(),
      retries: z.number(),
    }),
  )
  export const AuthError = NamedError.create(
    "ProviderAuthError",
    z.object({
      providerID: z.string(),
      message: z.string(),
    }),
  )
  export const APIError = NamedError.create(
    "APIError",
    z.object({
      message: z.string(),
      statusCode: z.number().optional(),
      isRetryable: z.boolean(),
      responseHeaders: z.record(z.string(), z.string()).optional(),
      responseBody: z.string().optional(),
      metadata: z.record(z.string(), z.string()).optional(),
    }),
  )
  export type APIError = z.infer<typeof APIError.Schema>
  export const ContextOverflowError = NamedError.create(
    "ContextOverflowError",
    z.object({ message: z.string(), responseBody: z.string().optional() }),
  )
  export const UnknownError = NamedError.create(
    "UnknownError",
    z.object({ message: z.string() }),
  )

  export const OutputFormatText = z
    .object({
      type: z.literal("text"),
    })
    

  export const OutputFormatJsonSchema = z
    .object({
      type: z.literal("json_schema"),
      schema: z.record(z.string(), z.any()),
      retryCount: z.number().int().min(0).default(2),
    })
    

  export const Format = z.discriminatedUnion("type", [OutputFormatText, OutputFormatJsonSchema])
  export type OutputFormat = z.infer<typeof Format>

  const PartBase = z.object({
    id: z.string(),
    sessionID: z.string(),
    messageID: z.string(),
  })

  export const SnapshotPart = PartBase.extend({
    type: z.literal("snapshot"),
    snapshot: z.string(),
  })
  export type SnapshotPart = z.infer<typeof SnapshotPart>

  export const PatchPart = PartBase.extend({
    type: z.literal("patch"),
    hash: z.string(),
    files: z.string().array(),
  })
  export type PatchPart = z.infer<typeof PatchPart>

  export const TextPart = PartBase.extend({
    type: z.literal("text"),
    text: z.string(),
    synthetic: z.boolean().optional(),
    ignored: z.boolean().optional(),
    time: z
      .object({
        start: z.number(),
        end: z.number().optional(),
      })
      .optional(),
    metadata: z.record(z.string(), z.any()).optional(),
  })
  export type TextPart = z.infer<typeof TextPart>

  export const ReasoningPart = PartBase.extend({
    type: z.literal("reasoning"),
    text: z.string(),
    metadata: z.record(z.string(), z.any()).optional(),
    time: z.object({
      start: z.number(),
      end: z.number().optional(),
    }),
  })
  export type ReasoningPart = z.infer<typeof ReasoningPart>

  const FilePartSourceBase = z.object({
    text: z
      .object({
        value: z.string(),
        start: z.number().int(),
        end: z.number().int(),
      })
      ,
  })

  export const FileSource = FilePartSourceBase.extend({
    type: z.literal("file"),
    path: z.string(),
  })

  export const SymbolSource = FilePartSourceBase.extend({
    type: z.literal("symbol"),
    path: z.string(),
    range: LSP.Range,
    name: z.string(),
    kind: z.number().int(),
  })

  export const ResourceSource = FilePartSourceBase.extend({
    type: z.literal("resource"),
    clientName: z.string(),
    uri: z.string(),
  })

  export const FilePartSource = z.discriminatedUnion("type", [FileSource, SymbolSource, ResourceSource])

  export const FilePart = PartBase.extend({
    type: z.literal("file"),
    mime: z.string(),
    filename: z.string().optional(),
    url: z.string(),
    source: FilePartSource.optional(),
  })
  export type FilePart = z.infer<typeof FilePart>

  export const AgentPart = PartBase.extend({
    type: z.literal("agent"),
    name: z.string(),
    source: z
      .object({
        value: z.string(),
        start: z.number().int(),
        end: z.number().int(),
      })
      .optional(),
  })
  export type AgentPart = z.infer<typeof AgentPart>

  export const CompactionPart = PartBase.extend({
    type: z.literal("compaction"),
    auto: z.boolean(),
  })
  export type CompactionPart = z.infer<typeof CompactionPart>

  export const SubtaskPart = PartBase.extend({
    type: z.literal("subtask"),
    prompt: z.string(),
    description: z.string(),
    agent: z.string(),
    model: z
      .object({
        providerID: z.string(),
        modelID: z.string(),
      })
      .optional(),
    command: z.string().optional(),
  })
  export type SubtaskPart = z.infer<typeof SubtaskPart>

  export const RetryPart = PartBase.extend({
    type: z.literal("retry"),
    attempt: z.number(),
    error: APIError.Schema,
    time: z.object({
      created: z.number(),
    }),
  })
  export type RetryPart = z.infer<typeof RetryPart>

  export const StepStartPart = PartBase.extend({
    type: z.literal("step-start"),
    snapshot: z.string().optional(),
  })
  export type StepStartPart = z.infer<typeof StepStartPart>

  export const StepFinishPart = PartBase.extend({
    type: z.literal("step-finish"),
    reason: z.string().optional().default("unknown"),
    snapshot: z.string().optional(),
    cost: z.number(),
    tokens: z.object({
      total: z.number().optional(),
      input: z.number(),
      output: z.number(),
      reasoning: z.number(),
      cache: z.object({
        read: z.number(),
        write: z.number(),
        /** Request TTL/refresh estimate; absent for providers with unknown expiry. */
        ttlSeconds: z.number().optional(),
        refreshedAt: z.number().optional(),
      }),
    }),
  })
  export type StepFinishPart = z.infer<typeof StepFinishPart>

  export const ToolStatePending = z
    .object({
      status: z.literal("pending"),
      input: z.record(z.string(), z.any()),
      raw: z.string(),
    })
    

  export type ToolStatePending = z.infer<typeof ToolStatePending>

  export const ToolStateRunning = z
    .object({
      status: z.literal("running"),
      input: z.record(z.string(), z.any()),
      title: z.string().optional(),
      metadata: z.record(z.string(), z.any()).optional(),
      time: z.object({
        start: z.number(),
      }),
    })
    
  export type ToolStateRunning = z.infer<typeof ToolStateRunning>

  export const ToolStateCompleted = z
    .object({
      status: z.literal("completed"),
      input: z.record(z.string(), z.any()),
      output: z.string(),
      title: z.string(),
      metadata: z.record(z.string(), z.any()),
      time: z.object({
        start: z.number(),
        end: z.number(),
        compacted: z.number().optional(),
      }),
      attachments: FilePart.array().optional(),
    })
    
  export type ToolStateCompleted = z.infer<typeof ToolStateCompleted>

  export const ToolStateError = z
    .object({
      status: z.literal("error"),
      input: z.record(z.string(), z.any()),
      error: z.string(),
      metadata: z.record(z.string(), z.any()).optional(),
      time: z.object({
        start: z.number(),
        end: z.number(),
      }),
    })
    
  export type ToolStateError = z.infer<typeof ToolStateError>

  export const ToolState = z
    .discriminatedUnion("status", [ToolStatePending, ToolStateRunning, ToolStateCompleted, ToolStateError])
    

  /**
   * C1 (async tools, PLAN.md §3). One result of an async call after its first
   * one. Append-only: `sent` is set when the result first goes to the model
   * (`after` = id of the assistant message it follows, DD2) and never moves.
   */
  export const ToolAsyncResult = z.object({
    seq: z.number().int(),
    status: AsyncToolsContract.ResultStatus,
    output: z.string(),
    at: z.number(),
    sent: z
      .object({
        after: z.string(),
        at: z.number(),
        /** seqs of unsent progress results joined into this one when it was sent. */
        merged: z.number().int().array().optional(),
      })
      .optional(),
  })
  export type ToolAsyncResult = z.infer<typeof ToolAsyncResult>

  /**
   * C1. Present on a tool call that runs async (DD1). `state.status` keeps its
   * four values: it stays `running` while `phase` is `running`, then becomes
   * `completed` / `error` with the full output for the UI.
   */
  export const ToolAsync = z.object({
    /** Work id shown to the model and the user (= BackgroundTask id). */
    ref: z.string(),
    policy: AsyncToolsContract.Policy,
    phase: AsyncToolsContract.Phase,
    ended: AsyncToolsContract.Ended.optional(),
    /** The running first result, as sent. */
    first: z.object({ output: z.string(), at: z.number() }),
    results: ToolAsyncResult.array(),
    deadline: z.number(),
  })
  export type ToolAsync = z.infer<typeof ToolAsync>

  export const ToolPart = PartBase.extend({
    type: z.literal("tool"),
    callID: z.string(),
    tool: z.string(),
    state: ToolState,
    metadata: z.record(z.string(), z.any()).optional(),
    async: ToolAsync.optional(),
  })
  export type ToolPart = z.infer<typeof ToolPart>

  /**
   * PR8a: the call's label (3 to 8 words for the activity row). Tool.define
   * saves it as `state.metadata.label`; before that lands, the model's own
   * `input.label` is used.
   */
  export function toolLabel(part: Pick<ToolPart, "state">): string | undefined {
    const state = part.state
    const saved = "metadata" in state ? state.metadata?.label : undefined
    const label = saved ?? state.input?.label
    return typeof label === "string" && label.trim() ? label.trim() : undefined
  }

  const Base = z.object({
    id: z.string(),
    sessionID: z.string(),
  })

  export const User = Base.extend({
    role: z.literal("user"),
    time: z.object({
      created: z.number(),
    }),
    format: Format.optional(),
    summary: z
      .object({
        title: z.string().optional(),
        body: z.string().optional(),
        diffs: Snapshot.FileDiff.array(),
      })
      .optional(),
    agent: z.string(),
    model: z.object({
      providerID: z.string(),
      modelID: z.string(),
    }),
    system: z.string().optional(),
    tools: z.record(z.string(), z.boolean()).optional(),
    // Passthrough metadata from the prompt input (e.g. the mobile composer's
    // `tools` options). Rides on the user message so every step of the turn
    // sees it; it is never written to the session's permission ruleset.
    metadata: z.record(z.string(), z.any()).optional(),
    variant: z.string().optional(),
    // Set when the turn runs as one of the user's platform bots (sent by
    // allternit-api). Bot turns use the bot's identity and never load the
    // user's personal instruction files or skills (runtime/bots/bot-turn.ts).
    bot: BotTurnInfo.optional(),
    // C1 (async tools): a synthetic results-only message carrying late
    // results. Never a person turn: no text, not shown as a user bubble.
    async: z.object({ kind: z.literal("results") }).optional(),
    // C1 / DD14 (Haiku 5.5): the id of the assistant message (the
    // results-only response) this queued user message must follow.
    placeAfter: z.string().optional(),
  })
  export type User = z.infer<typeof User>

  // zod/v4 can throw while building large discriminated unions that include
  // nested discriminated unions from NamedError schemas. Keep runtime validation
  // strict, but avoid the compiled-server crash seen on /v1/session/:id/message.
  export const Part = z
    .union([
      TextPart,
      SubtaskPart,
      ReasoningPart,
      FilePart,
      ToolPart,
      StepStartPart,
      StepFinishPart,
      SnapshotPart,
      PatchPart,
      AgentPart,
      RetryPart,
      CompactionPart,
    ])
    
  export type Part = z.infer<typeof Part>

  // Enterprise-grade error schema compatible with Zod v4
  // Using z.object instead of discriminatedUnion to avoid Zod v4 runtime bug
  export const Assistant = Base.extend({
    role: z.literal("assistant"),
    time: z.object({
      created: z.number(),
      completed: z.number().optional(),
    }),
    error: z
      .object({
        name: z.string(),
        message: z.string(),
        data: z.any().optional(),
        retries: z.number().optional(),
        statusCode: z.number().optional(),
        isRetryable: z.boolean().optional(),
        providerID: z.string().optional(),
      })
      .optional()
      ,
    parentID: z.string(),
    modelID: z.string(),
    providerID: z.string(),
    /**
     * @deprecated
     */
    mode: z.string(),
    agent: z.string(),
    path: z.object({
      cwd: z.string(),
      root: z.string(),
    }),
    summary: z.boolean().optional(),
    cost: z.number(),
    tokens: z.object({
      total: z.number().optional(),
      input: z.number(),
      output: z.number(),
      reasoning: z.number(),
      cache: z.object({
        read: z.number(),
        write: z.number(),
        /** Request TTL/refresh estimate; absent for providers with unknown expiry. */
        ttlSeconds: z.number().optional(),
        refreshedAt: z.number().optional(),
      }),
    }),
    /** Token counts were estimated because the provider reported none. */
    tokensEstimated: z.boolean().optional(),
    /**
     * The step's variable tail (PromptSegments.tailText) as sent right before
     * this reply. toModelMessages replays it unchanged, so history stays
     * append-only: Claude binds thinking blocks to the exact prefix that made them.
     */
    tail: z.string().optional(),
    /** Memory entries this turn touched, collected from memory tool parts (never model self-report). */
    memory_refs: z
      .array(
        z.object({
          id: z.string(),
          title: z.string().optional(),
          action: z.enum(["recalled", "saved", "updated", "deleted"]),
          /** Absent for saved memories; "past_chat" for turns from earlier chats. */
          source: z.literal("past_chat").optional(),
          date: z.string().optional(),
          session_id: z.string().optional(),
        }),
      )
      .max(10)
      .optional(),
    answerPolicy: z.object({
      version: z.literal(1), selected: z.string().optional(), returned: z.string().optional(),
      status: z.enum(['accepted', 'repairing', 'rejected']), attempt: z.number().int(), problems: z.array(z.string()),
    }).optional(),
    structured: z.any().optional(),
    variant: z.string().optional(),
    finish: z.string().optional(),
    /**
     * Open-lane handoff: a refused turn answered by an open model instead
     * (`from`/`to` are `provider/model` ids). Set by Allternit Cloud's
     * handoff marker or by the prompt loop's own refusal handoff.
     */
    handoff: z.object({ from: z.string(), to: z.string() }).optional(),
  })
  export type Assistant = z.infer<typeof Assistant>

  export const Info = z.discriminatedUnion("role", [User, Assistant])
  export type Info = z.infer<typeof Info>

  export const Event = {
    Updated: BusEvent.define(
      "message.updated",
      z.object({
        info: Info,
      }),
    ),
    Removed: BusEvent.define(
      "message.removed",
      z.object({
        sessionID: z.string(),
        messageID: z.string(),
      }),
    ),
    PartUpdated: BusEvent.define(
      "message.part.updated",
      z.object({
        part: Part,
      }),
    ),
    PartDelta: BusEvent.define(
      "message.part.delta",
      z.object({
        sessionID: z.string(),
        messageID: z.string(),
        partID: z.string(),
        field: z.string(),
        delta: z.string(),
        /**
         * The delta's durable trace sequence (SessionTrace). Chat bridges use
         * it as the resume cursor: after a dropped stream they replay the
         * session trace after it and skip live deltas already replayed.
         */
        traceSeq: z.number().int().optional(),
      }),
    ),
    PartRemoved: BusEvent.define(
      "message.part.removed",
      z.object({
        sessionID: z.string(),
        messageID: z.string(),
        partID: z.string(),
      }),
    ),
    /** C5: an async tool call's phase changed or it got a new result. */
    ToolAsyncUpdated: BusEvent.define(AsyncToolsContract.TOOL_ASYNC_UPDATED, AsyncToolsContract.ToolAsyncUpdated),
  }

  export const WithParts = z.object({
    info: Info,
    parts: z.array(Part),
  })
  export type WithParts = z.infer<typeof WithParts>

  /** Up to this many characters, a data file's text goes to the model inline. */
  export const DATA_FILE_INLINE_MAX_CHARS = 20_000

  /** Types a provider takes as a raw file part (images, PDF, audio, video). */
  export function isModelMediaType(mime: string): boolean {
    const m = mime.toLowerCase()
    return m.startsWith("image/") || m === "application/pdf" || m.startsWith("audio/") || m.startsWith("video/")
  }

  function isTextLike(mime: string): boolean {
    const m = mime.toLowerCase().split(";")[0]!.trim()
    return (
      m.startsWith("text/") ||
      m === "application/json" ||
      m.endsWith("+json") ||
      m === "application/x-ndjson" ||
      m === "application/ndjson" ||
      m === "application/xml" ||
      m.endsWith("+xml") ||
      m === "application/yaml" ||
      m === "application/x-yaml"
    )
  }

  function dataUrlBytes(url: string): Buffer | undefined {
    if (!url.startsWith("data:")) return undefined
    const comma = url.indexOf(",")
    if (comma < 0) return undefined
    const body = url.slice(comma + 1)
    return url.slice(0, comma).endsWith(";base64") ? Buffer.from(body, "base64") : Buffer.from(decodeURIComponent(body))
  }

  function formatSize(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  }

  /** The user's own text in a message, to see what the composer already inlined. */
  export function userTextOf(parts: readonly Part[]): string {
    return parts
      .filter((p): p is TextPart => p.type === "text" && !p.synthetic && !p.ignored)
      .map((p) => p.text)
      .join("\n")
  }

  /**
   * What the model reads for a non-media file part (CSV, TSV, JSON, XLSX,
   * plain text…). Never the raw file: providers reject these types and CLI
   * brains drop them. Text up to DATA_FILE_INLINE_MAX_CHARS goes inline;
   * a bigger, binary or already-inlined file gets a short note pointing at
   * run_code. The web composer inlines small files itself as
   * "[Attached file: <name>]", so then only the note is sent.
   */
  export function dataFileText(
    part: { url: string; mime: string; filename?: string },
    userText = "",
    options: { bare?: boolean } = {},
  ): string {
    const name = part.filename || "file"
    const bytes = dataUrlBytes(part.url)
    const facts = [part.mime, bytes ? formatSize(bytes.length) : undefined].filter(Boolean).join(", ")
    const note = (reason: string) => `Attached file ${name} (${facts}): ${reason}; use run_code to read it.`
    if (userText.includes(`[Attached file: ${name}]`)) return note("its text is in the message above")
    if (!isTextLike(part.mime)) return note("binary, not shown inline")
    if (!bytes) return note("not shown inline")
    const text = bytes.toString("utf8")
    if (text.length > DATA_FILE_INLINE_MAX_CHARS) return note("too large to show inline")
    return options.bare ? text : `[Attached file: ${name}]\n${text}\n[/Attached file]`
  }

  const CLEARED_TOOL_RESULT = "[Old tool result content cleared]"

  /**
   * Tools whose results carry text the person did not write (web pages, mail,
   * connector and MCP results, past chats, resources), by tool id. Their text
   * reaches the model inside an untrusted fence. Mail reaches the runtime
   * through connector and MCP tools; the agent-email tools return only status.
   */
  const UNTRUSTED_TOOL_SOURCE: Record<string, FenceSource> = {
    webfetch: "web",
    websearch: "web",
    codesearch: "web",
    lookup: "web",
    connector_search: "connector",
    history_recall: "past_chat",
    thread_read: "past_chat",
    thread_recent: "past_chat",
    thread_search: "past_chat",
    resource: "resource",
  }

  /** The fence source for a tool id, or undefined when its result is not fenced. */
  export function untrustedSourceOf(toolName: string): FenceSource | undefined {
    if (toolName.startsWith("mcp__")) return "mcp"
    return UNTRUSTED_TOOL_SOURCE[toolName]
  }

  /** Options for `toModelMessages`. */
  export type ToModelMessagesOptions = {
    /**
     * Async tool placement (PLAN.md S3b). `mode` defaults to
     * `ProviderTransform.asyncToolsMode(model)`; `pending` defaults to "stage"
     * (unsent results go after the last response). The request loop persists
     * anchors with `AsyncPlacement.stage` + `applySent` and renders with
     * `pending: "omit"`; `carried` comes from `AsyncPlacement.carriedCalls`.
     */
    flattenAsync?: boolean
    async?: Partial<AsyncPlacement.Options>
  }

  /**
   * A fence nonce derived from the fenced text, so a replayed result is
   * byte-identical in every request (prompt cache; preserved thinking, DD2).
   * Text can't carry its own hash, and marker-looking text is neutralized.
   */
  function stableNonce(source: FenceSource, text: string): string {
    return createHash("sha256").update(`gizzi-fence\0${source}\0${text}`).digest("hex").slice(0, 16)
  }

  export function toModelMessages(
    input: WithParts[],
    model: Provider.Model,
    options: ToModelMessagesOptions = {},
  ): ModelMessage[] {
    const result: UIMessage[] = []
    const toolNames = new Set<string>()
    // Async tool calls (S3b): first results, late results at their anchors,
    // placeAfter, results-only messages, carry-forward, emulated wait pairs.
    const placement = AsyncPlacement.plan(input, {
      mode: options.async?.mode ?? ProviderTransform.asyncToolsMode(model),
      pending: options.async?.pending,
      carried: options.async?.carried,
      now: options.async?.now,
    })
    const native = placement.mode === "native"
    const flatten = options.flattenAsync || placement.mode === "off"
    /** Assistant UI message -> id of the stored message it came from (anchor for late results). */
    const anchorOf = new Map<UIMessage, string>()
    // Track media from tool results that need to be injected as user messages
    // for providers that don't support media in tool results.
    //
    // OpenAI-compatible APIs only support string content in tool results, so we need
    // to extract media and inject as user messages. Other SDKs (anthropic, google,
    // bedrock) handle type: "content" with media parts natively.
    //
    // Only apply this workaround if the model actually supports image input -
    // otherwise there's no point extracting images.
    const supportsMediaInToolResults = (() => {
      if (model.api.npm === "@ai-sdk/anthropic") return true
      if (model.api.npm === "@ai-sdk/openai") return true
      if (model.api.npm === "@ai-sdk/google") {
        const id = model.api.id.toLowerCase()
        return id.includes("gemini-3") && !id.includes("gemini-2")
      }
      return false
    })()

    // Results whose text someone other than the person wrote are fenced here,
    // on the model-facing copy only; stored parts and the UI keep the raw text.
    const fence = (text: string, source: FenceSource | undefined) =>
      source && text && text !== CLEARED_TOOL_RESULT
        ? fenceUntrusted(text, source, { nonce: stableNonce(source, text) })
        : text

    const toModelOutput = (output: unknown, source?: FenceSource) => {
      if (typeof output === "string") {
        return { type: "text", value: fence(output, source) }
      }

      if (typeof output === "object") {
        const outputObject = output as {
          text: string
          attachments?: Array<{ mime: string; url: string }>
        }
        const attachments = (outputObject.attachments ?? []).filter((attachment) => {
          return attachment.url.startsWith("data:") && attachment.url.includes(",")
        })

        return {
          type: "content",
          value: [
            { type: "text", text: fence(outputObject.text, source) },
            ...attachments.map((attachment) => ({
              type: "media",
              mediaType: attachment.mime,
              data: iife(() => {
                const commaIndex = attachment.url.indexOf(",")
                return commaIndex === -1 ? attachment.url : attachment.url.slice(commaIndex + 1)
              }),
            })),
          ],
        }
      }

      return { type: "json", value: output as never }
    }

    for (const msg of placement.messages) {
      if (msg.parts.length === 0) continue
      // A results-only message (C1 User.async) carries no person text: its
      // late results are placed after the response they follow.
      if (msg.info.role === "user" && msg.info.async) continue

      if (msg.info.role === "user") {
        const userMessage: UIMessage = {
          id: msg.info.id,
          role: "user",
          parts: [],
        }
        result.push(userMessage)
        for (const part of msg.parts) {
          if (part.type === "text" && !part.ignored)
            userMessage.parts.push({
              type: "text",
              text: part.text,
            })
          // text/plain and directory files are converted into text parts, ignore them
          if (part.type === "file" && part.mime !== "text/plain" && part.mime !== "application/x-directory") {
            if (isModelMediaType(part.mime))
              userMessage.parts.push({
                type: "file",
                url: part.url,
                mediaType: part.mime,
                filename: part.filename,
              })
            // A data file (CSV, XLSX, JSON…) goes to the model as text; the
            // stored part stays for run_code. Providers reject these types
            // as raw file parts and CLI brains drop them.
            else
              userMessage.parts.push({
                type: "text",
                text: "\n\n" + dataFileText(part, userTextOf(msg.parts)),
              })
          }

          if (part.type === "compaction") {
            userMessage.parts.push({
              type: "text",
              text: "What did we do so far?",
            })
          }
          if (part.type === "subtask") {
            userMessage.parts.push({
              type: "text",
              text: "The following tool was executed by the user",
            })
          }
        }
      }

      // A cloud environment's Setup step (SessionEnvironment.SETUP_MODE) is
      // for people; the model gets a short synthetic note on the user turn.
      if (msg.info.role === "assistant" && msg.info.mode === "environment-setup") continue

      if (msg.info.role === "assistant") {
        const differentModel = `${model.providerID}/${model.id}` !== `${msg.info.providerID}/${msg.info.modelID}`
        const media: Array<{ mime: string; url: string }> = []

        if (
          msg.info.error &&
          !(
            MessageV2.AbortedError.isInstance(msg.info.error) &&
            msg.parts.some((part) => part.type !== "step-start" && part.type !== "reasoning")
          )
        ) {
          continue
        }
        const assistantMessage: UIMessage = {
          id: msg.info.id,
          role: "assistant",
          parts: [],
        }
        for (const part of msg.parts) {
          if (part.type === "text")
            assistantMessage.parts.push({
              type: "text",
              text: part.text,
              ...(differentModel ? {} : { providerMetadata: part.metadata }),
            })
          if (part.type === "step-start")
            assistantMessage.parts.push({
              type: "step-start",
            })
          if (part.type === "tool") {
            if (flatten && part.tool === "wait" && placement.asyncCalls.size) continue
            toolNames.add(part.tool)
            // An async call's first result is its running result (C1 first),
            // whatever the call's state is now; its later results go after
            // their anchors. The output is set after conversion.
            if (part.async && placement.asyncCalls.get(part.callID) === part) {
              const results = part.async.results
              const final = results.find(r => r.status !== "running")
              const text = flatten
                ? [...results.map(r => r.output), ...(!final ? [AsyncToolsText.stoppedUnknownOutcome] : [])].filter(Boolean).join("\n")
                : part.async.first.output
              const common = {
                type: ("tool-" + part.tool) as `tool-${string}`,
                toolCallId: part.callID,
                input: part.state.input,
                ...(differentModel ? {} : { callProviderMetadata: part.metadata }),
              }
              if (flatten && final?.status !== "completed") {
                assistantMessage.parts.push({ ...common, state: "output-error", errorText: fenced(part.tool, text) })
              } else {
                assistantMessage.parts.push({ ...common, state: "output-available", output: text })
              }
              continue
            }
            if (part.state.status === "completed") {
              const outputText = part.state.time.compacted ? CLEARED_TOOL_RESULT : part.state.output
              const attachments = part.state.time.compacted ? [] : (part.state.attachments ?? [])

              // For providers that don't support media in tool results, extract media files
              // (images, PDFs) to be sent as a separate user message
              const isMediaAttachment = (a: { mime: string }) =>
                a.mime.startsWith("image/") || a.mime === "application/pdf"
              const mediaAttachments = attachments.filter(isMediaAttachment)
              const nonMediaAttachments = attachments.filter((a) => !isMediaAttachment(a))
              if (!supportsMediaInToolResults && mediaAttachments.length > 0) {
                media.push(...mediaAttachments)
              }
              const finalAttachments = supportsMediaInToolResults ? attachments : nonMediaAttachments

              const output =
                finalAttachments.length > 0
                  ? {
                      text: outputText,
                      attachments: finalAttachments,
                    }
                  : outputText

              assistantMessage.parts.push({
                type: ("tool-" + part.tool) as `tool-${string}`,
                state: "output-available",
                toolCallId: part.callID,
                input: part.state.input,
                output,
                ...(differentModel ? {} : { callProviderMetadata: part.metadata }),
              })
            }
            if (part.state.status === "error")
              assistantMessage.parts.push({
                type: ("tool-" + part.tool) as `tool-${string}`,
                state: "output-error",
                toolCallId: part.callID,
                input: part.state.input,
                errorText: part.state.error,
                ...(differentModel ? {} : { callProviderMetadata: part.metadata }),
              })
            // Handle pending/running tool calls to prevent dangling tool_use blocks
            // Anthropic/Claude APIs require every tool_use to have a corresponding tool_result
            if (part.state.status === "pending" || part.state.status === "running")
              assistantMessage.parts.push({
                type: ("tool-" + part.tool) as `tool-${string}`,
                state: "output-error",
                toolCallId: part.callID,
                input: part.state.input,
                errorText: "[Tool execution was interrupted]",
                ...(differentModel ? {} : { callProviderMetadata: part.metadata }),
              })
          }
          if (part.type === "reasoning") {
            // A compaction summary's thinking was produced against the whole
            // pre-compaction history; replayed after the summary it no longer matches.
            if (msg.info.summary) continue
            // Claude to Claude on the same provider: pass the block back unchanged and
            // let the API drop what the current model can't read (never strip it here).
            const claudeToClaude =
              msg.info.providerID === model.providerID &&
              msg.info.modelID.toLowerCase().includes("claude") &&
              model.id.toLowerCase().includes("claude")
            assistantMessage.parts.push({
              type: "reasoning",
              text: part.text,
              ...(differentModel && !claudeToClaude ? {} : { providerMetadata: part.metadata }),
            })
          }
        }
        if (assistantMessage.parts.length > 0) {
          // The step's tail went out after the previous messages and before this
          // reply: joined to a user message before it, else its own user message
          // (the same shape PromptSegments.withTail sent).
          if (msg.info.tail) {
            const prev = result[result.length - 1]
            if (prev?.role === "user") prev.parts.push({ type: "text", text: msg.info.tail })
            else
              result.push({
                id: Identifier.ascending("message"),
                role: "user",
                parts: [{ type: "text", text: msg.info.tail }],
              })
          }
          result.push(assistantMessage)
          anchorOf.set(assistantMessage, msg.info.id)
          // Attach only at the anchor that delivers completion. Sending the
          // file on the original running call would leak it into earlier turns.
          const completed = new Set<string>()
          for (const part of msg.parts) {
            if (part.type !== "tool" || !part.async) continue
            if (flatten || placement.firsts.get(part.callID)?.status === "completed") completed.add(part.callID)
          }
          if (!flatten) {
            for (const item of placement.late.get(msg.info.id) ?? []) {
              if (item.status === "completed") completed.add(item.callID)
            }
          }
          for (const id of completed) {
            const state = placement.asyncCalls.get(id)?.state
            if (state?.status !== "completed" || state.time.compacted) continue
            for (const file of state.attachments ?? []) {
              if (!file.url.startsWith("data:") || !file.url.includes(",")) continue
              if ((file.mime.startsWith("image/") && model.capabilities.input.image) ||
                  (file.mime === "application/pdf" && model.capabilities.input.pdf)) media.push(file)
            }
          }
          // Inject pending media as a user message for providers that don't support
          // media (images, PDFs) in tool results
          if (media.length > 0) {
            result.push({
              id: Identifier.ascending("message"),
              role: "user",
              parts: [
                {
                  type: "text" as const,
                  text: "Attached image(s) from tool result:",
                },
                ...media.map((attachment) => ({
                  type: "file" as const,
                  url: attachment.url,
                  mediaType: attachment.mime,
                })),
              ],
            })
          }
        }
      }
    }

    const tools = Object.fromEntries(
      Array.from(toolNames).map((toolName) => {
        const source = untrustedSourceOf(toolName)
        return [toolName, { toModelOutput: (output: unknown) => toModelOutput(output, source) }]
      }),
    )

    // One UI message at a time (convertToModelMessages keeps no state across
    // messages), so late results can go right after their anchor's messages.
    const output: ModelMessage[] = []
    for (const ui of result.filter((msg) => msg.parts.some((part) => part.type !== "step-start"))) {
      const chunk = convertToModelMessages([ui], {
        //@ts-expect-error (convertToModelMessages expects a ToolSet but only actually needs tools[name]?.toModelOutput)
        tools,
      })
      const anchor = anchorOf.get(ui)
      if (!flatten && anchor !== undefined && placement.asyncCalls.size > 0) {
        asyncFirstResults(chunk)
        placeLate(chunk, anchor)
      }
      output.push(...chunk)
    }
    return output

    function fenced(tool: string, text: string): string {
      const source = untrustedSourceOf(tool)
      return source ? fence(AsyncToolsRules.escapeAngleBrackets(text), source) : text
    }

    /** Text output for a result; `failed` is an error result (is_error, then `status` on the Claude wire). */
    function resultOutput(status: AsyncPlacement.Status, value: string) {
      return status === "failed" ? { type: "error-text" as const, value } : { type: "text" as const, value }
    }

    function withTag(providerOptions: unknown, kind: "first" | "late", status: AsyncPlacement.Status) {
      const base = (providerOptions ?? {}) as Record<string, Record<string, unknown> | undefined>
      const key = AsyncToolsContract.PROVIDER_OPTIONS_KEY
      const tag = AsyncPlacement.tag(kind, status)[key]
      return { ...base, [key]: { ...(base[key] ?? {}), ...tag } }
    }

    /** Sets each async call's first result (running, or the final that replaced it) and its C2 tag. */
    function asyncFirstResults(chunk: ModelMessage[]) {
      for (const message of chunk) {
        if (message.role !== "tool") continue
        message.content = message.content.map((part) => {
          if (part.type !== "tool-result") return part
          const call = placement.asyncCalls.get(part.toolCallId)
          if (!call?.async) return part
          const replaced = placement.firsts.get(part.toolCallId)
          const status = replaced?.status ?? "running"
          // The running first result is Gizzi's own text; a final that
          // replaced it is tool output.
          const value = replaced ? fenced(call.tool, replaced.content) : call.async.first.output
          const next = { ...part, output: resultOutput(status, value) }
          if (native) next.providerOptions = withTag(part.providerOptions, "first", status) as typeof part.providerOptions
          return next
        })
      }
    }

    /** Puts the late results anchored at `anchor` right after its messages. */
    function placeLate(chunk: ModelMessage[], anchor: string) {
      const items = placement.late.get(anchor)
      if (!items?.length) return
      const last = chunk[chunk.length - 1]
      if (native) {
        const parts = items.map((item) => ({
          type: "tool-result" as const,
          toolCallId: item.callID,
          toolName: item.tool,
          output: resultOutput(item.status, fenced(item.tool, item.content)),
          providerOptions: withTag(undefined, "late", item.status),
        }))
        if (last?.role === "tool") last.content = [...last.content, ...parts] as typeof last.content
        else chunk.push({ role: "tool", content: parts } as ModelMessage)
        return
      }
      // Emulated (DD7): late results ride in the answer to the model's own
      // wait call, or in a synthetic wait call/result pair.
      const texts = items.map((item) => AsyncPlacement.emulatedItem(item, fenced(item.tool, item.content)))
      if (last?.role === "tool") {
        const index = last.content.findIndex(
          (part) =>
            part.type === "tool-result" &&
            part.toolName === AsyncToolsContract.WAIT_TOOL_NAME &&
            !placement.asyncCalls.has(part.toolCallId) &&
            (part.output.type === "text" || part.output.type === "content"),
        )
        if (index >= 0) {
          const answer = last.content[index]!
          if (answer.type === "tool-result") {
            const extra = texts.join("\n\n")
            const outputValue =
              answer.output.type === "text"
                ? { type: "text" as const, value: `${answer.output.value}\n\n${extra}` }
                : answer.output.type === "content"
                  ? { type: "content" as const, value: [...answer.output.value, { type: "text" as const, text: extra }] }
                  : answer.output
            last.content = last.content.map((part, i) =>
              i === index ? { ...answer, output: outputValue } : part,
            ) as typeof last.content
            return
          }
        }
      }
      const id = AsyncPlacement.syntheticWaitID(anchor)
      const call = { type: "tool-call" as const, toolCallId: id, toolName: AsyncToolsContract.WAIT_TOOL_NAME, input: {} }
      // After a response with no calls the wait call joins that response
      // (two assistant messages in a row would be merged anyway).
      if (last?.role === "assistant" && Array.isArray(last.content)) last.content = [...last.content, call]
      else chunk.push({ role: "assistant", content: [call] })
      chunk.push(
        {
          role: "tool",
          content: [
            {
              type: "tool-result",
              toolCallId: id,
              toolName: AsyncToolsContract.WAIT_TOOL_NAME,
              output: { type: "text", value: AsyncPlacement.emulatedWaitAnswer(texts) },
            },
          ],
        },
      )
    }
  }

  export const stream = fn(Identifier.schema("session"), async function* (sessionID) {
    const size = 50
    let offset = 0
    while (true) {
      const rows = Database.use((db) =>
        db
          .select()
          .from(MessageTable)
          .where(eq(MessageTable.session_id, sessionID))
          // Ids are ascending, so they break same-millisecond ties (and keep
          // offset pages stable) where time_created alone doesn't.
          .orderBy(desc(MessageTable.time_created), desc(MessageTable.id))
          .limit(size)
          .offset(offset)
          .all(),
      )
      if (rows.length === 0) break

      const ids = rows.map((row) => row.id)
      const partsByMessage = new Map<string, MessageV2.Part[]>()
      if (ids.length > 0) {
        const partRows = Database.use((db) =>
          db
            .select()
            .from(PartTable)
            .where(inArray(PartTable.message_id, ids))
            .orderBy(PartTable.message_id, PartTable.id)
            .all(),
        )
        for (const row of partRows) {
          const part = {
            ...row.data,
            id: row.id,
            sessionID: row.session_id,
            messageID: row.message_id,
          } as MessageV2.Part
          const list = partsByMessage.get(row.message_id)
          if (list) list.push(part)
          else partsByMessage.set(row.message_id, [part])
        }
      }

      for (const row of rows) {
        const info = { ...row.data, id: row.id, sessionID: row.session_id } as MessageV2.Info
        yield {
          info,
          parts: partsByMessage.get(row.id) ?? [],
        }
      }

      offset += rows.length
      if (rows.length < size) break
    }
  })

  /**
   * Message infos only (no part payloads), oldest first. For cheap rollups
   * such as the session tasks list, which is polled while tasks run.
   */
  export function infos(sessionID: string): MessageV2.Info[] {
    const rows = Database.use((db) =>
      db
        .select()
        .from(MessageTable)
        .where(eq(MessageTable.session_id, sessionID))
        .orderBy(MessageTable.time_created, MessageTable.id)
        .all(),
    )
    return rows.map((row) => ({ ...row.data, id: row.id, sessionID: row.session_id }) as MessageV2.Info)
  }

  export const parts = fn(Identifier.schema("message"), async (message_id) => {
    const rows = Database.use((db) =>
      db.select().from(PartTable).where(eq(PartTable.message_id, message_id)).orderBy(PartTable.id).all(),
    )
    return rows.map(
      (row) => ({ ...row.data, id: row.id, sessionID: row.session_id, messageID: row.message_id }) as MessageV2.Part,
    )
  })

  /** Task provenance checks need no message parts, attachments or tool output. */
  export function hasTaskAnchor(sessionID: string, messageID: string): boolean {
    const row = Database.use(db => db.select().from(MessageTable).where(eq(MessageTable.id, messageID)).get())
    return row?.session_id === sessionID && (row.data.role === "user" || row.data.role === "assistant")
  }

  export const get = fn(
    z.object({
      sessionID: Identifier.schema("session"),
      messageID: Identifier.schema("message"),
    }),
    async (input): Promise<WithParts> => {
      const row = Database.use((db) => db.select().from(MessageTable).where(eq(MessageTable.id, input.messageID)).get())
      if (!row) throw new Error(`Message not found: ${input.messageID}`)
      const info = { ...row.data, id: row.id, sessionID: row.session_id } as MessageV2.Info
      return {
        info,
        parts: await parts(input.messageID),
      }
    },
  )

  export async function filterCompacted(stream: AsyncIterable<MessageV2.WithParts>) {
    const result = [] as MessageV2.WithParts[]
    const completed = new Set<string>()
    for await (const msg of stream) {
      result.push(msg)
      if (
        msg.info.role === "user" &&
        completed.has(msg.info.id) &&
        msg.parts.some((part) => part.type === "compaction")
      )
        break
      if (msg.info.role === "assistant" && msg.info.summary && msg.info.finish) completed.add(msg.info.parentID)
    }
    result.reverse()
    return result
  }

  export function fromError(e: unknown, ctx: { providerID: string }) {
    switch (true) {
      case e instanceof DOMException && e.name === "AbortError":
        return new MessageV2.AbortedError(
          { message: e.message },
          {
            cause: e,
          },
        ).toObject()
      case MessageV2.OutputLengthError.isInstance(e):
        return e
      case LoadAPIKeyError.isInstance(e):
        return new MessageV2.AuthError(
          {
            providerID: ctx.providerID,
            message: e.message,
          },
          { cause: e },
        ).toObject()
      case (e as SystemError)?.code === "ECONNRESET":
        return new MessageV2.APIError(
          {
            message: "Connection reset by server",
            isRetryable: true,
            metadata: {
              code: (e as SystemError).code ?? "",
              syscall: (e as SystemError).syscall ?? "",
              message: (e as SystemError).message ?? "",
            },
          },
          { cause: e },
        ).toObject()
      case APICallError.isInstance(e):
        const parsed = ProviderError.parseAPICallError({
          providerID: ctx.providerID,
          error: e,
        })
        if (parsed.type === "context_overflow") {
          return new MessageV2.ContextOverflowError(
            {
              message: parsed.message,
              responseBody: parsed.responseBody,
            },
            { cause: e },
          ).toObject()
        }

        return new MessageV2.APIError(
          {
            message: parsed.message,
            statusCode: parsed.statusCode,
            isRetryable: parsed.isRetryable,
            responseHeaders: parsed.responseHeaders,
            responseBody: parsed.responseBody,
            metadata: parsed.metadata,
          },
          { cause: e },
        ).toObject()
      case e instanceof Error:
        const genericParsed = ProviderError.parseUnknownProviderError({
          providerID: ctx.providerID,
          error: e,
        })
        return new MessageV2.APIError(
          {
            message: genericParsed.message,
            statusCode: genericParsed.statusCode,
            isRetryable: genericParsed.isRetryable,
            responseBody: genericParsed.responseBody,
            metadata: genericParsed.metadata,
          },
          { cause: e },
        ).toObject()
      default:
        try {
          const parsed = ProviderError.parseStreamError(e)
          if (parsed) {
            if (parsed.type === "context_overflow") {
              return new MessageV2.ContextOverflowError(
                {
                  message: parsed.message,
                  responseBody: parsed.responseBody,
                },
                { cause: e },
              ).toObject()
            }
            return new MessageV2.APIError(
              {
                message: parsed.message,
                isRetryable: parsed.isRetryable,
                responseBody: parsed.responseBody,
              },
              {
                cause: e,
              },
            ).toObject()
          }
        } catch {
          // Best-effort provider-error coercion; the raw error shape is
          // re-examined below, so a failed probe is safe to drop.
        }
        if (typeof e === "object" && e !== null) {
          const parsed = ProviderError.parseUnknownProviderError({
            providerID: ctx.providerID,
            error: e,
          })
          return new MessageV2.APIError(
            {
              message: parsed.message,
              statusCode: parsed.statusCode,
              isRetryable: parsed.isRetryable,
              responseBody: parsed.responseBody,
              metadata: parsed.metadata,
            },
            { cause: e },
          ).toObject()
        }
        return new MessageV2.UnknownError(
          { message: String(e) },
          { cause: e },
        ).toObject()
    }
  }
}
