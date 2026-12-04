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
    

  export const ToolPart = PartBase.extend({
    type: z.literal("tool"),
    callID: z.string(),
    tool: z.string(),
    state: ToolState,
    metadata: z.record(z.string(), z.any()).optional(),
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

  export function toModelMessages(input: WithParts[], model: Provider.Model): ModelMessage[] {
    const result: UIMessage[] = []
    const toolNames = new Set<string>()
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
      source && text && text !== CLEARED_TOOL_RESULT ? fenceUntrusted(text, source) : text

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

    for (const msg of input) {
      if (msg.parts.length === 0) continue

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
            toolNames.add(part.tool)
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

    return convertToModelMessages(
      result.filter((msg) => msg.parts.some((part) => part.type !== "step-start")),
      {
        //@ts-expect-error (convertToModelMessages expects a ToolSet but only actually needs tools[name]?.toModelOutput)
        tools,
      },
    )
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
