import type { ModelMessage } from "ai"
import { mergeDeep, unique } from "remeda"
import type { JSONSchema7 } from "@ai-sdk/provider"
import type { Provider } from "@/runtime/providers/provider"
import type { ModelsDev } from "@/runtime/providers/adapters/models"
import { iife } from "@/shared/util/iife"
import { ModelThinking } from "@/runtime/providers/discovery/model-thinking"
import { Flag } from "@/runtime/context/flag/flag"
import { AsyncToolsContract } from "@/shared/async-tools/contract"
import {
  DEFAULT_OUTPUT_TOKEN_MAX,
  OUTPUT_TOKEN_CAPS,
  PROMPT_CACHE_KEY_DEFAULT,
  REASONING_OUTPUT_HEADROOM,
  type OutputCallType,
} from "@/runtime/session/guardrail-defaults"

type Modality = NonNullable<ModelsDev.Model["modalities"]>["input"][number]

function mimeToModality(mime: string): Modality | undefined {
  if (mime.startsWith("image/")) return "image"
  if (mime.startsWith("audio/")) return "audio"
  if (mime.startsWith("video/")) return "video"
  if (mime === "application/pdf") return "pdf"
  return undefined
}

export namespace ProviderTransform {
  export const OUTPUT_TOKEN_MAX = Flag.GIZZI_EXPERIMENTAL_OUTPUT_TOKEN_MAX || DEFAULT_OUTPUT_TOKEN_MAX

  /** Bare Claude id with "." read as "-" (`anthropic.claude-opus-5.5` -> `claude-opus-5-5`), else undefined. */
  function claudeID(modelID: string): string | undefined {
    const id = modelID.slice(modelID.lastIndexOf("/") + 1).toLowerCase().replaceAll(".", "-")
    return id.includes("claude-") ? id : undefined
  }

  /** Claude models that return a 400 on forced tool_choice ("any" / "tool"); "auto" and "none" still work. */
  export function rejectsForcedToolChoice(model: Provider.Model): boolean {
    const id = claudeID(model.api.id)
    return !!id && /claude-(opus-5-5|sonnet-5-5|fable-5-[12]|mythos-5-[12])/.test(id)
  }

  /** Claude models that return a 400 on temperature / top_p / top_k. */
  export function rejectsSampling(model: Provider.Model): boolean {
    const id = claudeID(model.api.id)
    return !!id && /claude-(opus-(4-[78]|5)|sonnet-5|haiku-5|fable|mythos)/.test(id)
  }

  /**
   * Claude models that bind thinking blocks to the conversation that produced
   * them ("preserved thinking"): editing an earlier turn invalidates every later
   * block, a 400 on enforced accounts (every account on Fable / Mythos 5.2).
   */
  export function bindsThinking(modelID: string): boolean {
    const id = claudeID(modelID)
    return !!id && /claude-(opus-5-[56]|sonnet-5-[56]|haiku-5-5|fable-5-[12]|mythos-5-[12])/.test(id)
  }

  /**
   * Request fields the bundled @ai-sdk/anthropic (2.0.65) can't send, added to
   * the JSON body in Provider's fetch wrapper:
   * - `effort: "xhigh"`: the SDK's enum stops at max, so the level rides the
   *   `x-gizzi-effort` header (LLM.stream) and lands in `output_config` here.
   * - `thinking.display: "updates"` (direct Anthropic): Claude 5.x returns the
   *   notes it writes between tool calls as thinking blocks, empty by default.
   * - `thinking.block_binding: drop_block` (direct Anthropic): a thinking block
   *   whose prefix changed is dropped instead of failing the request.
   */
  export function claudeWire(
    model: Provider.Model,
    body: string,
    effort: string | null,
  ): { body: string; betas: string[] } | undefined {
    const id = claudeID(model.api.id)
    if (!id) return undefined
    const direct = model.providerID === "anthropic"
    const updates = direct && /claude-(opus-5-5|sonnet-5-5|fable-5|mythos-5-[12])/.test(id)
    const binds = direct && bindsThinking(id)
    // Effort xhigh exists on the Claude 5 family only.
    const xhigh = effort === "xhigh" && /claude-(opus-5|sonnet-5|haiku-5|fable|mythos)/.test(id)
    if (!updates && !binds && !xhigh) return undefined
    let json: Record<string, any>
    try {
      json = JSON.parse(body)
    } catch {
      return undefined
    }
    const betas: string[] = []
    if (updates || binds) {
      const thinking = json.thinking ?? { type: "adaptive" }
      if (thinking.type === "adaptive") {
        if (updates && thinking.display === undefined) {
          thinking.display = "updates"
          betas.push("thinking-display-updates-2026-08-18")
        }
        if (binds && thinking.block_binding === undefined) {
          thinking.block_binding = { prefix_mismatch_behavior: "drop_block" }
          betas.push("thinking-binding-controls-2026-08-01")
        }
        json.thinking = thinking
      }
    }
    if (xhigh) json.output_config = { ...json.output_config, effort: "xhigh" }
    return { body: JSON.stringify(json), betas }
  }

  /** SDK packages that write the Anthropic Messages body, where the async rewrite applies (DD3). */
  export const CLAUDE_ASYNC_WIRE_NPM: ReadonlySet<string> = new Set([
    "@ai-sdk/anthropic",
    "@ai-sdk/google-vertex/anthropic",
    "@allternit/foundry-anthropic",
  ])

  /** Content of a `failed` result whose own content had no text (the API rejects an empty one). */
  export const ASYNC_FAILED_EMPTY_CONTENT = "The tool call failed."

  /**
   * Async tools on the Claude wire (DD3, C3). The bundled @ai-sdk/anthropic
   * (2.0.65) writes no `status` and has no wait tool, so LLM.stream sends the
   * C3 header and this rewrites the JSON body:
   * - the function tool `wait` becomes
   *   `{"type":"wait_20261101","name":"wait","max_wait_seconds":N}` (its
   *   `cache_control` kept) when the header declares the wait tool;
   * - each `tool_result` block named in the header by (tool_use_id, ordinal)
   *   gets its `status` and loses `is_error`. `completed` is written as no
   *   `status` (the spec's own form: "A block with neither status nor
   *   is_error means the same"). A `failed` block's content is made non-empty
   *   text. A block never carries both `status` and `is_error`.
   * Returns undefined when the body isn't JSON (sent as is).
   */
  export function claudeAsyncWire(body: string, header: AsyncToolsContract.Header): string | undefined {
    let json: Record<string, any>
    try {
      json = JSON.parse(body)
    } catch {
      return undefined
    }
    // The runtime owns history, model failover and compaction for this
    // protocol. Never silently discard a caller's server-side instructions.
    if (!json || typeof json !== "object" || Array.isArray(json)) return undefined
    if (header.wait || header.results.length) {
      for (const field of ["thread", "fallbacks", "compaction"]) {
        if (Object.hasOwn(json, field)) throw new Error("Async tools cannot send the " + field + " parameter")
      }
    }
    if (header.wait && Array.isArray(json.tools)) {
      const max = asyncMaxWaitSeconds(header.wait.maxWaitSeconds)
      json.tools = json.tools.map((entry: any) => {
        if (!entry || entry.name !== AsyncToolsContract.WAIT_TOOL_NAME) return entry
        if (entry.type !== undefined && entry.type !== "custom") return entry
        return {
          type: AsyncToolsContract.WAIT_TOOL_TYPE,
          name: AsyncToolsContract.WAIT_TOOL_NAME,
          ...(max !== undefined ? { max_wait_seconds: max } : {}),
          ...(entry.cache_control !== undefined ? { cache_control: entry.cache_control } : {}),
        }
      })
    }
    if (header.results.length && Array.isArray(json.messages)) {
      const wanted = new Map<string, AsyncToolsContract.ResultStatus>()
      for (const [id, ordinal, status] of header.results) wanted.set(`${id}\u0000${ordinal}`, status)
      const seen = new Map<string, number>()
      for (const message of json.messages) {
        if (message?.role !== "user" || !Array.isArray(message.content)) continue
        for (const block of message.content) {
          if (block?.type !== "tool_result" || typeof block.tool_use_id !== "string") continue
          const ordinal = seen.get(block.tool_use_id) ?? 0
          seen.set(block.tool_use_id, ordinal + 1)
          const status = wanted.get(`${block.tool_use_id}\u0000${ordinal}`)
          if (!status) continue
          delete block.is_error
          delete block.status
          if (status === "completed") continue
          if (status === "failed") block.content = failedContent(block.content)
          block.status = status
        }
      }
    }
    return JSON.stringify(json)
  }

  /** `max_wait_seconds` on the wire: an integer from 1 to 86400, or left out (no limit sent). */
  function asyncMaxWaitSeconds(value: number | undefined): number | undefined {
    if (value === undefined || !Number.isFinite(value)) return undefined
    return Math.min(
      AsyncToolsContract.MAX_WAIT_SECONDS_MAX,
      Math.max(AsyncToolsContract.MAX_WAIT_SECONDS_MIN, Math.round(value)),
    )
  }

  /** `failed` content must be text and can't be empty (make-tool-calls-async, "The values of status"). */
  function failedContent(content: unknown): unknown {
    if (typeof content === "string") return content.trim() ? content : ASYNC_FAILED_EMPTY_CONTENT
    if (!Array.isArray(content)) return ASYNC_FAILED_EMPTY_CONTENT
    const texts = content.filter((b: any) => b?.type === "text" && typeof b.text === "string")
    const joined = texts.map((b: any) => b.text).join("\n")
    if (!joined.trim()) return ASYNC_FAILED_EMPTY_CONTENT
    return texts.length === content.length ? content : joined
  }

  /**
   * C3 header for a request (DD3), built from the C2 tags on its tool-result
   * parts. Takes the prompt as the provider gets it (after
   * `ProviderTransform.message`, so ids are the sanitized ones the body
   * carries). Each tagged result is named by (toolCallId, ordinal), where the
   * ordinal counts every tool-result part of that call in prompt order, tagged
   * or not: the order the Anthropic body writes its `tool_result` blocks in.
   * Returns undefined when there is nothing to send.
   */
  export function asyncWireHeader(
    prompt: ReadonlyArray<{ role: string; content: unknown }>,
    opts: { wait?: { maxWaitSeconds?: number } },
  ): AsyncToolsContract.Header | undefined {
    const results: AsyncToolsContract.HeaderResult[] = []
    const seen = new Map<string, number>()
    for (const message of prompt) {
      if (message.role !== "tool" || !Array.isArray(message.content)) continue
      for (const part of message.content as Array<{ type?: string; toolCallId?: unknown; providerOptions?: unknown }>) {
        if (part?.type !== "tool-result" || typeof part.toolCallId !== "string") continue
        const ordinal = seen.get(part.toolCallId) ?? 0
        seen.set(part.toolCallId, ordinal + 1)
        const tag = AsyncToolsContract.readTag(part.providerOptions)
        if (tag) results.push([part.toolCallId, ordinal, tag.status])
      }
    }
    if (!opts.wait && !results.length) return undefined
    const max = asyncMaxWaitSeconds(opts.wait?.maxWaitSeconds)
    return {
      v: 1,
      ...(opts.wait ? { wait: max !== undefined ? { maxWaitSeconds: max } : {} } : {}),
      results,
    }
  }

  /**
   * The fetch wrapper's async step (Provider.getSDK): reads the C3 header,
   * always strips it (it never reaches the network, whatever the SDK), and on
   * a Claude-wire SDK rewrites the POST body with `claudeAsyncWire`.
   * Mutates and returns `init`; `headers` becomes a Headers object only when
   * the C3 header was present.
   */
  export function applyAsyncWire<T extends { method?: string; headers?: unknown; body?: unknown }>(
    npm: string,
    init: T,
  ): { init: T; present: boolean; header?: AsyncToolsContract.Header; rewritten: boolean } {
    if (!init.headers) return { init, present: false, rewritten: false }
    const headers = new Headers(init.headers as HeadersInit)
    const value = headers.get(AsyncToolsContract.HEADER)
    if (value === null) return { init, present: false, rewritten: false }
    headers.delete(AsyncToolsContract.HEADER)
    ;(init as { headers?: unknown }).headers = headers
    const header = AsyncToolsContract.decodeHeader(value)
    if (!header || !CLAUDE_ASYNC_WIRE_NPM.has(npm)) return { init, present: true, header, rewritten: false }
    if (init.method !== "POST" || typeof init.body !== "string") return { init, present: true, header, rewritten: false }
    const body = claudeAsyncWire(init.body, header)
    if (body === undefined) return { init, present: true, header, rewritten: false }
    ;(init as { body?: unknown }).body = body
    return { init, present: true, header, rewritten: true }
  }

  /**
   * Async tools availability (spec/async-tools.md "Availability", copied
   * 2026-12-10). Model keys are bare Claude ids as `asyncToolsModelKey` makes
   * them. Routes Gizzi can't send natively are still listed, so the table
   * matches the spec; `ASYNC_TOOLS_NATIVE_ROUTES` decides what runs native.
   */
  const ASYNC_TOOLS_CLAUDE_API = [
    "claude-fable-5-2",
    "claude-mythos-5-2",
    "claude-fable-5-1",
    "claude-mythos-5-1",
    "claude-fable-5",
    "claude-mythos-5",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
    "claude-sonnet-5",
    "claude-haiku-5-5",
    "claude-opus-4-8",
  ] as const
  export const ASYNC_TOOLS_AVAILABILITY: Record<AsyncToolsRoute, readonly string[]> = {
    // Claude API.
    anthropic: ASYNC_TOOLS_CLAUDE_API,
    // Claude Models on Google Cloud (Anthropic managed and Google managed).
    vertex: ASYNC_TOOLS_CLAUDE_API,
    // Microsoft Foundry: hosted on Anthropic has the full Claude API list,
    // hosted on Azure only this one. Gizzi can't tell them apart, so it uses
    // the smaller list, which works on both.
    foundry: [
      "claude-opus-5-5",
      "claude-opus-5",
      "claude-sonnet-5-5",
      "claude-sonnet-5",
      "claude-haiku-5-5",
      "claude-opus-4-8",
    ],
    // Claude Platform on AWS. No Gizzi provider routes here yet.
    "claude-platform-aws": [
      "claude-fable-5-2",
      "claude-fable-5-1",
      "claude-fable-5",
      "claude-opus-5-5",
      "claude-opus-5",
      "claude-sonnet-5-5",
      "claude-sonnet-5",
      "claude-haiku-5-5",
      "claude-opus-4-8",
    ],
    // Amazon Bedrock: InvokeModel only, never Converse. @ai-sdk/amazon-bedrock
    // sends Converse and E-3 (a native InvokeModel transport) is not picked,
    // so Bedrock runs emulated (see ASYNC_TOOLS_NATIVE_ROUTES).
    bedrock: [
      "claude-fable-5-2",
      "claude-mythos-5-2",
      "claude-fable-5-1",
      "claude-mythos-5-1",
      "claude-fable-5",
      "claude-opus-5-5",
      "claude-opus-5",
      "claude-sonnet-5-5",
      "claude-sonnet-5",
      "claude-haiku-5-5",
      "claude-opus-4-8",
    ],
    other: [],
  }
  /** Routes where Gizzi sends async tools natively (DD7, DD13). */
  export const ASYNC_TOOLS_NATIVE_ROUTES: ReadonlySet<AsyncToolsRoute> = new Set<AsyncToolsRoute>([
    "anthropic",
    "vertex",
    "foundry",
    "claude-platform-aws",
  ])

  export type AsyncToolsRoute = "anthropic" | "vertex" | "foundry" | "claude-platform-aws" | "bedrock" | "other"

  /**
   * The platform a model's requests go to, for the async tools table.
   * `gateway` (self-hosted proxies) and Allternit Cloud are "other": a proxy
   * may drop the fields, and the Cloud routes models itself (DD7, DD15).
   */
  export function asyncToolsRoute(model: Pick<Provider.Model, "providerID" | "api">): AsyncToolsRoute {
    if (model.providerID === "gateway") return "other"
    switch (model.api.npm) {
      case "@ai-sdk/anthropic":
        return model.providerID === "anthropic" ? "anthropic" : "other"
      case "@ai-sdk/google-vertex/anthropic":
        return "vertex"
      case "@allternit/foundry-anthropic":
        return "foundry"
      case "@ai-sdk/amazon-bedrock":
        return "bedrock"
    }
    return "other"
  }

  /**
   * Bare Claude family id (`claude-opus-5-5`, `claude-opus-5`) from any
   * provider id: `anthropic.claude-opus-5-5-v1:0`, `claude-opus-5@20261101`,
   * `claude-opus-5-20261001`. A dated snapshot is not read as a minor version.
   */
  export function asyncToolsModelKey(modelID: string): string | undefined {
    const id = claudeID(modelID)
    if (!id) return undefined
    const m = /claude-(fable|mythos|opus|sonnet|haiku)-(\d{1,2})(?:-(\d{1,2}))?(?=$|[-@:_])/.exec(id)
    if (!m) return undefined
    return m[3] ? `claude-${m[1]}-${m[2]}-${m[3]}` : `claude-${m[1]}-${m[2]}`
  }

  /**
   * Async tools engine mode for a model (DD7, DD13):
   * - `native`: a listed model on a native route (Claude API, Google Cloud,
   *   Foundry, Claude Platform on AWS); results carry `status` and the wait
   *   tool is `wait_20261101`.
   * - `emulated`: everything else (non-Claude, unlisted Claude, Bedrock
   *   Converse, gateways, Allternit Cloud), or a route that returned "does not
   *   support async tools" (`opts.emulated`, DD12).
   * - `off`: only when config disables async tools (`opts.enabled === false`).
   */
  export function asyncToolsMode(
    model: Pick<Provider.Model, "providerID" | "api">,
    opts?: { enabled?: boolean; emulated?: boolean },
  ): AsyncToolsContract.Mode {
    if (opts?.enabled === false) return "off"
    if (opts?.emulated) return "emulated"
    const route = asyncToolsRoute(model)
    if (!ASYNC_TOOLS_NATIVE_ROUTES.has(route)) return "emulated"
    const key = asyncToolsModelKey(model.api.id)
    return key && ASYNC_TOOLS_AVAILABILITY[route].includes(key) ? "native" : "emulated"
  }

  // Maps npm package to the key the AI SDK expects for providerOptions
  function sdkKey(npm: string): string | undefined {
    switch (npm) {
      case "@ai-sdk/openai":
        return "openai"
      case "@ai-sdk/anthropic":
        return "anthropic"
      case "@ai-sdk/google":
        return "google"
    }
    return undefined
  }

  function normalizeMessages(
    msgs: ModelMessage[],
    model: Provider.Model,
    options: Record<string, unknown>,
  ): ModelMessage[] {
    // Anthropic rejects messages with empty content - filter out empty string messages
    // and remove empty text/reasoning parts from array content
    if (model.api.npm === "@ai-sdk/anthropic") {
      msgs = msgs
        .map((msg) => {
          if (typeof msg.content === "string") {
            if (msg.content === "") return undefined
            return msg
          }
          if (!Array.isArray(msg.content)) return msg
          const filtered = msg.content.filter((part) => {
            if (part.type === "text") return part.text !== ""
            // Claude 5.x returns thinking with empty text (display "omitted"): the
            // signature is the block, so keep it and send it back unchanged.
            if (part.type === "reasoning") {
              const meta = (part as { providerOptions?: { anthropic?: { signature?: string; redactedData?: string } } })
                .providerOptions?.anthropic
              return part.text !== "" || !!meta?.signature || !!meta?.redactedData
            }
            return true
          })
          if (filtered.length === 0) return undefined
          return { ...msg, content: filtered }
        })
        .filter((msg): msg is ModelMessage => msg !== undefined && msg.content !== "")
    }

    if (model.api.id.includes("claude")) {
      return msgs.map((msg) => {
        if ((msg.role === "assistant" || msg.role === "tool") && Array.isArray(msg.content)) {
          msg.content = msg.content.map((part) => {
            if ((part.type === "tool-call" || part.type === "tool-result") && "toolCallId" in part) {
              return {
                ...part,
                toolCallId: part.toolCallId.replace(/[^a-zA-Z0-9_-]/g, "_"),
              }
            }
            return part
          }) as typeof msg.content
        }
        return msg
      })
    }
    if (typeof model.capabilities.interleaved === "object" && model.capabilities.interleaved.field) {
      const field = model.capabilities.interleaved.field
      return msgs.map((msg) => {
        if (msg.role === "assistant" && Array.isArray(msg.content)) {
          const reasoningParts = msg.content.filter((part: any) => part.type === "reasoning")
          const reasoningText = reasoningParts.map((part: any) => part.text).join("")

          // Filter out reasoning parts from content
          const filteredContent = msg.content.filter((part: any) => part.type !== "reasoning")

          // Include reasoning_content | reasoning_details directly on the message for all assistant messages
          if (reasoningText) {
            return {
              ...msg,
              content: filteredContent,
              providerOptions: {
                ...msg.providerOptions,
                openaiCompatible: {
                  ...(msg.providerOptions as any)?.openaiCompatible,
                  [field]: reasoningText,
                },
              },
            }
          }

          return {
            ...msg,
            content: filteredContent,
          }
        }

        return msg
      })
    }

    return msgs
  }

  function applyCaching(msgs: ModelMessage[], model: Provider.Model): ModelMessage[] {
    const system = msgs.filter((msg) => msg.role === "system").slice(0, 2)
    const final = msgs.filter((msg) => msg.role !== "system").slice(-2)

    const providerOptions = {
      anthropic: {
        cacheControl: { type: "ephemeral" },
      },
      openaiCompatible: {
        cache_control: { type: "ephemeral" },
      },
    }

    for (const msg of unique([...system, ...final])) {
      const useMessageLevelOptions = model.providerID === "anthropic"
      const shouldUseContentOptions = !useMessageLevelOptions && Array.isArray(msg.content) && msg.content.length > 0

      if (shouldUseContentOptions) {
        const lastContent = msg.content[msg.content.length - 1]
        if (lastContent && typeof lastContent === "object") {
          (lastContent as any).providerOptions = mergeDeep((lastContent as any).providerOptions ?? {}, providerOptions)
          continue
        }
      }

      msg.providerOptions = mergeDeep(msg.providerOptions ?? {}, providerOptions)
    }

    return msgs
  }

  function unsupportedParts(msgs: ModelMessage[], model: Provider.Model): ModelMessage[] {
    return msgs.map((msg) => {
      if (msg.role !== "user" || !Array.isArray(msg.content)) return msg

      const filtered = msg.content.map((part) => {
        if (part.type !== "file" && part.type !== "image") return part

        // Check for empty base64 image data
        if (part.type === "image") {
          const imageStr = part.image.toString()
          if (imageStr.startsWith("data:")) {
            const match = imageStr.match(/^data:([^;]+);base64,(.*)$/)
            if (match && (!match[2] || match[2].length === 0)) {
              return {
                type: "text" as const,
                text: "ERROR: Image file is empty or corrupted. Please provide a valid image.",
              }
            }
          }
        }

        const mime = part.type === "image" ? part.image.toString().split(";")[0].replace("data:", "") : part.mediaType
        const filename = part.type === "file" ? part.filename : undefined
        const modality = mimeToModality(mime)
        if (!modality) return part
        if (model.capabilities.input[modality]) return part

        const name = filename ? `"${filename}"` : modality
        return {
          type: "text" as const,
          text: `ERROR: Cannot read ${name} (this model does not support ${modality} input). Inform the user.`,
        }
      })

      return { ...msg, content: filtered }
    })
  }

  export function message(msgs: ModelMessage[], model: Provider.Model, options: Record<string, unknown>) {
    msgs = unsupportedParts(msgs, model)
    msgs = normalizeMessages(msgs, model, options)
    if (
      model.providerID === "anthropic" ||
      model.api.id.includes("anthropic") ||
      model.api.id.includes("claude") ||
      model.id.includes("anthropic") ||
      model.id.includes("claude") ||
      model.api.npm === "@ai-sdk/anthropic"
    ) {
      msgs = applyCaching(msgs, model)
    }

    // Remap providerOptions keys from stored providerID to expected SDK key
    const key = sdkKey(model.api.npm)
    if (key && key !== model.providerID) {
      const remap = (opts: Record<string, any> | undefined) => {
        if (!opts) return opts
        if (!(model.providerID in opts)) return opts
        const result = { ...opts }
        result[key] = result[model.providerID]
        delete result[model.providerID]
        // A provider whose id is `gizzi` shares the key of the async tools C2
        // tag (providerOptions.gizzi.async): the tag stays under `gizzi`.
        const moved = result[key]
        if (
          model.providerID === AsyncToolsContract.PROVIDER_OPTIONS_KEY &&
          moved &&
          typeof moved === "object" &&
          "async" in moved
        ) {
          const { async, ...rest } = moved as Record<string, unknown>
          result[key] = rest
          result[AsyncToolsContract.PROVIDER_OPTIONS_KEY] = { async }
        }
        return result
      }

      msgs = msgs.map((msg) => {
        if (!Array.isArray(msg.content)) return { ...msg, providerOptions: remap(msg.providerOptions) }
        return {
          ...msg,
          providerOptions: remap(msg.providerOptions),
          content: msg.content.map((part) => ({ ...part, providerOptions: remap((part as any).providerOptions) })),
        } as typeof msg
      })
    }

    return msgs
  }

  export function temperature(model: Provider.Model) {
    const id = model.id.toLowerCase()
    if (id.includes("qwen")) return 0.55
    if (id.includes("claude")) return undefined
    if (id.includes("gemini")) return 1.0
    if (id.includes("glm-4.6")) return 1.0
    if (id.includes("glm-4.7")) return 1.0
    if (id.includes("minimax-m2")) return 1.0
    if (id.includes("kimi-k2")) {
      // kimi-k2-thinking & kimi-k2.5 && kimi-k2p5 && kimi-k2-5
      if (["thinking", "k2.", "k2p", "k2-5"].some((s) => id.includes(s))) {
        return 1.0
      }
      return 0.6
    }
    return undefined
  }

  export function topP(model: Provider.Model) {
    const id = model.id.toLowerCase()
    if (id.includes("qwen")) return 1
    if (["minimax-m2", "gemini", "kimi-k2.5", "kimi-k2p5", "kimi-k2-5"].some((s) => id.includes(s))) {
      return 0.95
    }
    return undefined
  }

  export function topK(model: Provider.Model) {
    const id = model.id.toLowerCase()
    if (id.includes("minimax-m2")) {
      if (["m2.", "m25", "m21"].some((s) => id.includes(s))) return 40
      return 20
    }
    if (id.includes("gemini")) return 64
    return undefined
  }

  const WIDELY_SUPPORTED_EFFORTS = ["low", "medium", "high"]

  /** One option set per level from the shared thinking table, in the SDK's own shape. */
  function tableVariants(model: Provider.Model): Record<string, Record<string, any>> | undefined {
    const entry = ModelThinking.of(model.api.id) ?? ModelThinking.of(model.id)
    if (!entry) return undefined
    const option = (level: string): Record<string, any> => {
      switch (model.api.npm) {
        case "@ai-sdk/anthropic":
          // The bundled SDK's effort enum has no xhigh: claudeWire sends it from the header.
          return level === "xhigh" ? { thinking: { type: "adaptive" } } : { thinking: { type: "adaptive" }, effort: level }
        case "@ai-sdk/google":
          return { thinkingConfig: { includeThoughts: true, thinkingLevel: level } }
        case "@ai-sdk/openai":
          return { reasoningEffort: level, reasoningSummary: "auto", include: ["reasoning.encrypted_content"] }
        default:
          // OpenAI-compatible APIs (DeepSeek, Z.ai, gateways) take reasoning_effort.
          return { reasoningEffort: level }
      }
    }
    // Gemini 2.5 takes token budgets, not levels: keep the rules below for it.
    if (model.api.npm === "@ai-sdk/google" && model.api.id.includes("2.5")) return undefined
    return Object.fromEntries(entry.levels.map((level) => [level, option(level)]))
  }

  export function variants(model: Provider.Model): Record<string, Record<string, any>> {
    const fromTable = tableVariants(model)
    if (fromTable) return fromTable
    if (!model.capabilities.reasoning) return {}

    const id = model.id.toLowerCase()
    const isAnthropicAdaptive = ["opus-4-6", "opus-4.6", "sonnet-4-6", "sonnet-4.6"].some((v) =>
      model.api.id.includes(v),
    )
    const adaptiveEfforts = ["low", "medium", "high", "max"]
    if (
      id.includes("deepseek") ||
      id.includes("minimax") ||
      id.includes("glm") ||
      id.includes("kimi") ||
      id.includes("k2p5")
    )
      return {}

    switch (model.api.npm) {
      case "@ai-sdk/openai-compatible":
        return Object.fromEntries(WIDELY_SUPPORTED_EFFORTS.map((effort) => [effort, { reasoningEffort: effort }]))

      case "@ai-sdk/openai":
        // https://v5.ai-sdk.dev/providers/ai-sdk-providers/openai
        if (id === "gpt-5-pro") return {}
        const openaiEfforts = iife(() => {
          if (id.includes("codex")) {
            if (id.includes("5.2") || id.includes("5.3")) return [...WIDELY_SUPPORTED_EFFORTS, "xhigh"]
            return WIDELY_SUPPORTED_EFFORTS
          }
          const arr = [...WIDELY_SUPPORTED_EFFORTS]
          if (id.includes("gpt-5-") || id === "gpt-5") {
            arr.unshift("minimal")
          }
          if (model.release_date >= "2025-11-13") {
            arr.unshift("none")
          }
          if (model.release_date >= "2025-12-04") {
            arr.push("xhigh")
          }
          return arr
        })
        return Object.fromEntries(
          openaiEfforts.map((effort) => [
            effort,
            {
              reasoningEffort: effort,
              reasoningSummary: "auto",
              include: ["reasoning.encrypted_content"],
            },
          ]),
        )

      case "@ai-sdk/anthropic":
      // https://v5.ai-sdk.dev/providers/ai-sdk-providers/allternit

        if (isAnthropicAdaptive) {
          return Object.fromEntries(
            adaptiveEfforts.map((effort) => [
              effort,
              {
                thinking: {
                  type: "adaptive",
                },
                effort,
              },
            ]),
          )
        }

        return {
          medium: {
            thinking: {
              type: "enabled",
              budgetTokens: Math.min(10_240, Math.floor(model.limit.output / 3 - 1)),
            },
          },
          high: {
            thinking: {
              type: "enabled",
              budgetTokens: Math.min(16_000, Math.floor(model.limit.output / 2 - 1)),
            },
          },
          max: {
            thinking: {
              type: "enabled",
              budgetTokens: Math.min(31_999, model.limit.output - 1),
            },
          },
        }

      case "@ai-sdk/google":
        // https://v5.ai-sdk.dev/providers/ai-sdk-providers/google-generative-ai
        if (id.includes("2.5")) {
          return {
            medium: {
              thinkingConfig: {
                includeThoughts: true,
                thinkingBudget: 8192,
              },
            },
            high: {
              thinkingConfig: {
                includeThoughts: true,
                thinkingBudget: 16000,
              },
            },
            max: {
              thinkingConfig: {
                includeThoughts: true,
                thinkingBudget: 24576,
              },
            },
          }
        }
        let levels = ["low", "high"]
        if (id.includes("3.1")) {
          levels = ["low", "medium", "high"]
        }

        return Object.fromEntries(
          levels.map((effort) => [
            effort,
            {
              thinkingConfig: {
                includeThoughts: true,
                thinkingLevel: effort,
              },
            },
          ]),
        )

    }
    return {}
  }

  export function options(input: {
    model: Provider.Model
    sessionID: string
    providerOptions?: Record<string, any>
  }): Record<string, any> {
    const result: Record<string, any> = {}

    // openai and providers using openai package should set store to false by default.
    if (
      input.model.providerID === "openai" ||
      input.model.api.npm === "@ai-sdk/openai"
    ) {
      result["store"] = false
    }

    if (
      input.model.providerID === "baseten" ||
      ((input.model.providerID === "gizzi" || input.model.providerID === "gizziio") && ["kimi-k2-thinking", "glm-4.6"].includes(input.model.api.id))
    ) {
      result["chat_template_args"] = { enable_thinking: true }
    }

    if (["zai", "zhipuai"].includes(input.model.providerID) && input.model.api.npm === "@ai-sdk/openai-compatible") {
      result["thinking"] = {
        type: "enabled",
        clear_thinking: false,
      }
    }

    // O8: the session prompt-cache key is on by default; a provider opts out
    // with `setCacheKey: false` (openai always keeps it, as before).
    // openai-compatible passes unknown option keys into the request body
    // verbatim, so it gets the OpenAI wire name; typed SDKs map (or drop)
    // the camelCase option themselves.
    if (input.model.providerID === "openai" || cacheKeyEnabled(input.providerOptions)) {
      if (input.model.api.npm === "@ai-sdk/openai-compatible") result["prompt_cache_key"] = input.sessionID
      else result["promptCacheKey"] = input.sessionID
    }

    if (input.model.api.npm === "@ai-sdk/google") {
      result["thinkingConfig"] = {
        includeThoughts: true,
      }
      if (input.model.api.id.includes("gemini-3")) {
        result["thinkingConfig"]["thinkingLevel"] = "high"
      }
    }

    // Enable thinking by default for kimi-k2.5/k2p5 models using anthropic SDK
    const modelId = input.model.api.id.toLowerCase()
    if (
      input.model.api.npm === "@ai-sdk/anthropic" &&
      (modelId.includes("k2p5") || modelId.includes("kimi-k2.5") || modelId.includes("kimi-k2p5"))
    ) {
      result["thinking"] = {
        type: "enabled",
        budgetTokens: Math.min(16_000, Math.floor(input.model.limit.output / 2 - 1)),
      }
    }

    // Enable thinking for reasoning models on alibaba-cn (DashScope).
    // DashScope's OpenAI-compatible API requires `enable_thinking: true` in the request body
    // to return reasoning_content. Without it, models like kimi-k2.5, qwen-plus, qwen3, qwq,
    // deepseek-r1, etc. never output thinking/reasoning tokens.
    // Note: kimi-k2-thinking is excluded as it returns reasoning_content by default.
    if (
      input.model.providerID === "alibaba-cn" &&
      input.model.capabilities.reasoning &&
      input.model.api.npm === "@ai-sdk/openai-compatible" &&
      !modelId.includes("kimi-k2-thinking")
    ) {
      result["enable_thinking"] = true
    }

    if (input.model.api.id.includes("gpt-5") && !input.model.api.id.includes("gpt-5-chat")) {
      if (!input.model.api.id.includes("gpt-5-pro")) {
        result["reasoningEffort"] = "medium"
        result["reasoningSummary"] = "auto"
      }

      // Only set textVerbosity for non-chat gpt-5.x models
      // Chat models (e.g. gpt-5.2-chat-latest) only support "medium" verbosity
      if (
        input.model.api.id.includes("gpt-5.") &&
        !input.model.api.id.includes("codex") &&
        !input.model.api.id.includes("-chat")
      ) {
        result["textVerbosity"] = "low"
      }

      if (input.model.providerID.startsWith("gizzi") || input.model.providerID.startsWith("gizziio")) {
        result["promptCacheKey"] = input.sessionID
        result["include"] = ["reasoning.encrypted_content"]
        result["reasoningSummary"] = "auto"
      }
    }

    return result
  }

  export function smallOptions(model: Provider.Model) {
    if (
      model.providerID === "openai" ||
      model.api.npm === "@ai-sdk/openai"
    ) {
      if (model.api.id.includes("gpt-5")) {
        if (model.api.id.includes("5.")) {
          return { store: false, reasoningEffort: "low" }
        }
        return { store: false, reasoningEffort: "minimal" }
      }
      return { store: false }
    }
    if (model.providerID === "google") {
      // gemini-3 uses thinkingLevel, gemini-2.5 uses thinkingBudget
      if (model.api.id.includes("gemini-3")) {
        return { thinkingConfig: { thinkingLevel: "minimal" } }
      }
      return { thinkingConfig: { thinkingBudget: 0 } }
    }
    return {}
  }

  export function providerOptions(model: Provider.Model, options: { [x: string]: any }) {
    const key = sdkKey(model.api.npm) ?? model.providerID
    return { [key]: options }
  }

  export function cacheKeyEnabled(providerOptions?: Record<string, any>): boolean {
    const configured = providerOptions?.["setCacheKey"]
    return typeof configured === "boolean" ? configured : PROMPT_CACHE_KEY_DEFAULT
  }

  /**
   * O5: the output cap for one call. `callType` picks a row of
   * OUTPUT_TOKEN_CAPS (unknown/omitted = "answer", the previous global
   * default); reasoning models get REASONING_OUTPUT_HEADROOM on capped rows;
   * the model's own `limit.output` always clamps the result.
   */
  export function maxOutputTokens(model: Provider.Model, callType?: OutputCallType | string): number {
    const row = callType && callType in OUTPUT_TOKEN_CAPS ? (callType as OutputCallType) : "answer"
    const cap =
      row === "answer"
        ? OUTPUT_TOKEN_MAX
        : Math.min(OUTPUT_TOKEN_CAPS[row] + (model.capabilities?.reasoning ? REASONING_OUTPUT_HEADROOM : 0), OUTPUT_TOKEN_MAX)
    return Math.min(model.limit.output, cap) || cap
  }

  export function schema(model: Provider.Model, inputSchema: JSONSchema7): JSONSchema7 {
    // Convert integer enums to string enums for Google/Gemini
    if (model.providerID === "google" || model.api.id.includes("gemini")) {
      const sanitizeGemini = (obj: any): any => {
        if (obj === null || typeof obj !== "object") {
          return obj
        }

        if (Array.isArray(obj)) {
          return obj.map(sanitizeGemini)
        }

        const result: any = {}
        for (const [key, value] of Object.entries(obj)) {
          if (key === "enum" && Array.isArray(value)) {
            // Convert all enum values to strings
            result[key] = value.map((v) => String(v))
            // If we have integer type with enum, change type to string
            if (result.type === "integer" || result.type === "number") {
              result.type = "string"
            }
          } else if (typeof value === "object" && value !== null) {
            result[key] = sanitizeGemini(value)
          } else {
            result[key] = value
          }
        }

        // Filter required array to only include fields that exist in properties
        if (result.type === "object" && result.properties && Array.isArray(result.required)) {
          result.required = result.required.filter((field: any) => field in result.properties)
        }

        if (result.type === "array") {
          if (result.items == null) {
            result.items = {}
          }
          // Ensure items has at least a type if it's an empty object
          // This handles nested arrays like { type: "array", items: { type: "array", items: {} } }
          if (typeof result.items === "object" && !Array.isArray(result.items) && !result.items.type) {
            result.items.type = "string"
          }
        }

        // Remove properties/required from non-object types (Gemini rejects these)
        if (result.type && result.type !== "object") {
          delete result.properties
          delete result.required
        }

        return result
      }

      return sanitizeGemini(inputSchema)
    }

    return inputSchema
  }
}
