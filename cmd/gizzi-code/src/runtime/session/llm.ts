import { Guidance } from "./guidance"
import PROMPT_SAFETY from "./prompt/safety.txt"
import { Installation } from "@/shared/installation"
import { isPersonOnlyProvider, isPersonTurn, PERSON_TURN_HEADER } from "@/runtime/providers/person-plan/rules"
import * as TurnRouter from "@/runtime/routing/turn-router"
import { Provider } from "@/runtime/providers/provider"
import { Log } from "@/shared/util/log"
import {
  streamText,
  wrapLanguageModel,
  type ModelMessage,
  type StreamTextResult,
  type Tool,
  type ToolSet,
  tool,
  jsonSchema,
} from "ai"
import { mergeDeep, pipe } from "remeda"
import { ProviderTransform } from "@/runtime/providers/adapters/transform"
import { Config } from "@/runtime/context/config/config"
import { Instance } from "@/runtime/context/project/instance"
import type { Agent } from "@/runtime/loop/agent"
import type { MessageV2 } from "@/runtime/session/message-v2"
import { Plugin } from "@/runtime/integrations/plugin"
import { SystemPrompt } from "@/runtime/session/system"
import { headerParts } from "@/runtime/session/system-header"
import * as BotTurn from "@/runtime/bots/bot-turn"
import { appBotCaller } from "@/runtime/bots/app-bot-routing"
import { Flag } from "@/runtime/context/flag/flag"
import { PermissionNext } from "@/runtime/tools/guard/permission/next"
import { runWithStreamContext } from "@/runtime/session/stream-context"
import { Auth } from "@/runtime/integrations/auth"
import { SessionTrace } from "@/runtime/session/trace"
import { ContextProjector } from "@/runtime/session/context-projector"
import { ContextAccounting } from "@/runtime/session/context-accounting"
import { ContextBreakdown } from "@/runtime/session/context-breakdown"
import { ContextBreakdownStore } from "@/runtime/session/context-breakdown-store"
import { RuntimeTelemetry } from "@/runtime/telemetry"
import { Bus } from "@/shared/bus"
import { SessionContext } from "./context-event"
import { PromptSegments } from "./prompt-segments"
import { ToolFamilies } from "@/runtime/primitives/tool-families"
import type { OutputCallType } from "./guardrail-defaults"

export namespace LLM {
  const log = Log.create({ service: "llm" })
  export const OUTPUT_TOKEN_MAX = ProviderTransform.OUTPUT_TOKEN_MAX

  export type StreamInput = {
    guidance?: "lean"
    guidanceEnvironment?: string
    user: MessageV2.User
    sessionID: string
    model: Provider.Model
    agent: Agent.Info
    system: string[]
    abort: AbortSignal
    messages: ModelMessage[]
    small?: boolean
    tools: Record<string, Tool>
    retries?: number
    toolChoice?: "auto" | "required" | "none"
    mode?: 'plan' | 'build'  // Execution mode for system prompt
    /**
     * The session's surface for prompt choice (SystemPrompt.effectiveSurface:
     * the session's own, else its root's). chat/cowork/browser/design get the
     * chat stack; code or unset get the code stack.
     */
    surface?: SystemPrompt.PromptContext["surface"]
    plan?: Provider.AuthPlan
    /** O5: picks the output cap row; omitted = "answer" (the previous default). */
    callType?: OutputCallType
    /**
     * O8 variable tail: step-to-step content (goal progress, validation and
     * wrap-up reminders). Rendered after history, never in `system`, so the
     * cached prefix stays stable. See prompt-segments.ts.
     */
    tail?: string[]
  }

  export type StreamOutput = StreamTextResult<ToolSet, any>

  const HELPER_AGENTS = new Set(["title", "summary", "compaction"])

  export async function stream(input: StreamInput) {
    const l = log
      .clone()
      .tag("providerID", input.model.providerID)
      .tag("modelID", input.model.id)
      .tag("sessionID", input.sessionID)
      .tag("small", (input.small ?? false).toString())
      .tag("agent", input.agent.name)
      .tag("mode", input.agent.mode)
    l.info("stream", {
      modelID: input.model.id,
      providerID: input.model.providerID,
    })
    const [language, cfg, provider, auth] = await Promise.all([
      Provider.getLanguage(input.model, input.plan),
      Config.get(),
      Provider.getProvider(input.model.providerID),
      Auth.get(input.model.providerID),
    ])
    const externalBrain = language.provider === "subprocess" || language.provider === "subscription-fabric"
    if (externalBrain && !input.small && !HELPER_AGENTS.has(input.agent.name)) await Guidance.reportExternal(input.sessionID, language.provider)
    if (!externalBrain && !input.small && !HELPER_AGENTS.has(input.agent.name)) await Guidance.reportNative(input.sessionID, input.guidance === "lean" ? "lean" : "full")
    const lean = input.guidance === "lean" && !externalBrain && !input.small && !HELPER_AGENTS.has(input.agent.name)
    if (lean) {
      const state = await Guidance.get(input.sessionID)
      if (state.requested === "auto") {
        const authorized = await Guidance.begin(input.sessionID, { providerID: input.model.providerID, modelID: input.model.id,
          task: typeof input.user.metadata?.guidanceTask === "string" ? input.user.metadata.guidanceTask : "unspecified",
          environment: input.guidanceEnvironment ?? "local" })
        if (authorized.reason === "auto_evidence_context_changed") throw new Error("Guidance Auto requires a new session for this unevaluated route")
      }
    }
    const isCodex = provider.id === "openai" && auth?.type === "oauth"

    // A bot turn runs as the bot: its persona leads and the coding-agent
    // identity header is replaced (runtime/bots/bot-turn.ts).
    const bot = input.user.bot ?? BotTurn.get(input.sessionID)
    if (bot) BotTurn.mark(input.sessionID, bot)
    // Surface picks the stack; the user message's metadata adds the voice
    // (`reply_mode: "voice"`) and phone (`form_factor: "phone"`) blocks.
    // The tool-signal blocks (suggestions, delegation, project thread,
    // computer use) read the tools the model actually gets: prompt.ts
    // resolveTools already gated them, and this file's resolveTools drops the ones
    // this turn disables, so it runs first here. The person's own plans get
    // no tools. The roster caller (project thread or main chat) is read only
    // for app bot chats, from the cache the gating already filled.
    const personOnly = isPersonOnlyProvider(input.model.providerID)
    const toolIds = personOnly ? [] : Object.keys(await resolveTools(input))
    const caller =
      toolIds.includes("suggest_task") || toolIds.includes("thread_update")
        ? await appBotCaller(input.sessionID).catch(() => null)
        : null
    // The session's permission mode picks the autonomy block (mode-auto or
    // mode-ask; none in plan). getMode caches per session after one read.
    const permissionMode = await PermissionNext.getMode(input.sessionID).catch(() => undefined)
    const promptContext = SystemPrompt.context(input.surface, input.user.metadata, { toolIds, caller, permissionMode })
    const system = []
    system.push(
      headerParts({
        bot,
        // use agent prompt otherwise provider prompt
        agentPrompt: lean ? undefined : input.agent.prompt,
        // Codex OAuth: the header stack (provider or bot guidance) goes in
        // options.instructions below, so headerParts leaves it out here.
        codex: isCodex,
        provider: () => lean ? [Guidance.leanHeader, PROMPT_SAFETY] : SystemPrompt.provider(input.model, input.mode, promptContext),
        botGuidance: () => lean ? [Guidance.leanHeader, PROMPT_SAFETY] : SystemPrompt.bot(input.mode, promptContext),
        // any custom prompt passed into this call — already includes the last
        // user message's system override/append (see prompt.ts's loop(),
        // which folds lastUser.system into this array exactly once; do not
        // re-add input.user.system here or it gets applied twice).
        system: input.system,
      }).join("\n"),
    )

    const header = system[0]
    await Plugin.trigger(
      "experimental.chat.system.transform",
      { sessionID: input.sessionID, model: input.model },
      { system },
    )
    // rejoin to maintain 2-part structure for caching if header unchanged
    if (system.length > 2 && system[0] === header) {
      const rest = system.slice(1)
      system.length = 0
      system.push(header, rest.join("\n"))
    }

    const variant =
      !input.small && input.model.variants && input.user.variant ? input.model.variants[input.user.variant] : {}
    const base = input.small
      ? ProviderTransform.smallOptions(input.model)
      : ProviderTransform.options({
          model: input.model,
          sessionID: input.sessionID,
          providerOptions: provider.options,
        })
    let options: Record<string, any> = pipe(
      base,
      mergeDeep(input.model.options),
      mergeDeep(input.agent.options),
      mergeDeep(variant),
    )
    // Fast on the OpenAI API: the priority service tier.
    if (
      !input.small &&
      input.model.api.npm === "@ai-sdk/openai" &&
      (input.user.metadata as { service_tier?: unknown } | undefined)?.service_tier === "priority"
    ) {
      options.serviceTier = "priority"
    }
    if (isCodex) {
      // The same stack a non-Codex turn gets as its header (mode prompt included).
      options.instructions = lean ? [Guidance.leanHeader, PROMPT_SAFETY].join("\n") : bot
        ? SystemPrompt.bot(input.mode, promptContext).join("\n")
        : SystemPrompt.instructions(input.model, input.mode, promptContext)
    }
    // Forward service tier from API bridges (e.g. OpenAI `service_tier`) into
    // provider-specific options so the AI SDK can set the request body field.
    const serviceTier = input.user.metadata?.service_tier
    if (typeof serviceTier === "string") {
      options = mergeDeep(
        options,
        ProviderTransform.providerOptions(input.model, { serviceTier }),
      )
    }
    // Provider routing from API bridges (Allternit LLM gateway): the resolved
    // OpenRouter-style `provider` object is injected as a top-level body key.
    // Scoped to OpenAI-compatible providers (aggregators/OpenRouter); direct
    // SDKs (Anthropic, Google) must not receive it.
    const providerRouting = input.user.metadata?.provider_routing
    if (
      providerRouting !== null &&
      typeof providerRouting === "object" &&
      input.model.api.npm === "@ai-sdk/openai-compatible"
    ) {
      options = mergeDeep(
        options,
        ProviderTransform.providerOptions(input.model, { provider: providerRouting }),
      )
    }
    // BYO provider credentials from API bridges (Allternit LLM gateway): a
    // caller-supplied apiKey/baseURL rides the same per-turn metadata vehicle
    // as provider routing and overrides the provider's configured credentials
    // for this request only. SDK config options (not request body), so they
    // merge directly into `options`.
    const providerCredentials = input.user.metadata?.provider_routing_credentials
    if (
      providerCredentials !== null &&
      typeof providerCredentials === "object" &&
      input.model.api.npm === "@ai-sdk/openai-compatible"
    ) {
      const override: Record<string, any> = {}
      if (typeof providerCredentials["apiKey"] === "string") {
        override["apiKey"] = providerCredentials["apiKey"]
      }
      if (typeof providerCredentials["baseURL"] === "string") {
        override["baseURL"] = providerCredentials["baseURL"]
      }
      if (Object.keys(override).length > 0) {
        options = mergeDeep(options, override)
      }
    }

    const params = await Plugin.trigger(
      "chat.params",
      {
        sessionID: input.sessionID,
        agent: input.agent,
        model: input.model,
        provider,
        message: input.user,
      },
      {
        // Claude Opus 4.7+ and every Claude 5.x model return a 400 on any sampling parameter.
        temperature: input.model.capabilities.temperature && !ProviderTransform.rejectsSampling(input.model)
          ? (input.agent.temperature ?? ProviderTransform.temperature(input.model))
          : undefined,
        topP: ProviderTransform.rejectsSampling(input.model) ? undefined : (input.agent.topP ?? ProviderTransform.topP(input.model)),
        topK: ProviderTransform.rejectsSampling(input.model) ? undefined : ProviderTransform.topK(input.model),
        options,
      },
    )

    const { headers } = await Plugin.trigger(
      "chat.headers",
      {
        sessionID: input.sessionID,
        agent: input.agent,
        model: input.model,
        provider,
        message: input.user,
      },
      {
        headers: {},
      },
    )

    // O5: the call-type cap (transform.ts), tightened by the kernel plan's cap
    // for this turn when the turn router set one.
    const kernelCap = TurnRouter.outputCap(input.sessionID)
    const typeCap = isCodex ? undefined : ProviderTransform.maxOutputTokens(input.model, input.callType)
    const maxOutputTokens =
      typeCap === undefined ? undefined : kernelCap !== undefined ? Math.min(kernelCap, typeCap) : typeCap

    // O8: deterministic tool order so the [tools] prefix segment is stable.
    // The person's own plans are chat only: no tools reach them (contract §9.3).
    // (input.tools was already filtered by resolveTools above, before the prompt.)
    const tools = personOnly ? {} : PromptSegments.orderTools(input.tools)

    // LiteLLM and some Anthropic proxies require the tools parameter to be present
    // when message history contains tool calls, even if no tools are being used.
    // Add a dummy tool that is never called to satisfy this validation.
    // This is enabled for:
    // 1. Providers with "litellm" in their ID or API ID (auto-detected)
    // 2. Providers with explicit "litellmProxy: true" option (opt-in for custom gateways)
    const isLiteLLMProxy =
      provider.options?.["litellmProxy"] === true ||
      input.model.providerID.toLowerCase().includes("litellm") ||
      input.model.api.id.toLowerCase().includes("litellm")

    if (isLiteLLMProxy && Object.keys(tools).length === 0 && hasToolCalls(input.messages)) {
      tools["_noop"] = tool({
        description:
          "Placeholder for LiteLLM/Anthropic proxy compatibility - required when message history contains tool calls but no active tools are needed",
        inputSchema: jsonSchema({ type: "object", properties: {} }),
        execute: async () => ({ output: "", title: "", metadata: {} }),
      })
    }

    const projection = Flag.GIZZI_DISABLE_CONTEXT_PROJECTION
      ? { messages: input.messages, anomalies: [] }
      : ContextProjector.project(input.messages)
    // O8 stable prefix: [system][tools][pinned] precede history; the variable tail goes last.
    const projected = { ...projection, messages: PromptSegments.withTail(projection.messages, input.tail) }
    if (projected.anomalies.length) {
      const counts = (kind: string) => projected.anomalies.filter((item) => item.kind === kind).length
      RuntimeTelemetry.track("context_projection_repaired", {
        reordered: counts("tool_result_reordered"),
        synthesized: counts("tool_result_synthesized"),
        dropped: projected.anomalies.filter((item) => item.kind.includes("dropped")).length,
        merged: counts("consecutive_assistants_merged"),
      })
    }
    const context = ContextAccounting.measure({
      messages: projected.messages,
      system,
      tools,
      contextWindow: input.model.limit.context,
      reservedOutputTokens: maxOutputTokens ?? Math.min(32_000, input.model.limit.output),
    })
    // The context-window panel shows the session's own turns, not the hidden
    // helper calls (title, summary, compaction) that share its sessionID.
    // A brain with its own loop (CLI brains, signed-in app fabric) never sees
    // these tools or this prompt: it reports its own context instead.
    const brainOwnsContext = language.provider === "subprocess" || language.provider === "subscription-fabric"
    if (!input.small && !HELPER_AGENTS.has(input.agent.name) && !brainOwnsContext) {
      ContextBreakdownStore.record(
        ContextBreakdown.build({
          sessionID: input.sessionID,
          messageID: input.user.id,
          providerID: input.model.providerID,
          modelID: input.model.id,
          contextWindow: input.model.limit.context,
          system,
          instructions: input.system,
          tools,
          messages: projected.messages,
          // Filled in at read time (session route): compaction depends on this module.
          autoCompactBuffer: 0,
        }),
      )
    }
    Bus.publish(SessionContext.Event.Updated, {
      sessionID: input.sessionID,
      used: context.inputTokens,
      window: context.contextWindow || undefined,
      basis: context.basis,
    })
    SessionTrace.append({
      sessionID: input.sessionID,
      kind: "request.started",
      messageID: input.user.id,
      data: {
        requestID: input.user.id,
        providerID: input.model.providerID,
        modelID: input.model.id,
        agent: input.agent.name,
        toolNames: Object.keys(tools).filter((name) => name !== "invalid"),
        mcpToolNames: Object.keys(tools).filter((name) => name.includes(":")),
        messageCount: input.messages.length,
        projectedMessageCount: projected.messages.length,
        projectionRepairs: projected.anomalies,
        systemBlockCount: system.length,
        context,
        params: redactParams({
          temperature: params.temperature,
          topP: params.topP,
          topK: params.topK,
          maxOutputTokens,
          toolChoice: input.toolChoice,
          providerOptions: ProviderTransform.providerOptions(input.model, params.options),
        }),
      },
    })

    return runWithStreamContext({ sessionID: input.sessionID }, () =>
      streamText({
      // Raw model chunks are the sanctioned AI SDK sideband for
      // provider-internal events (see `includeRawChunks` below): the
      // subprocess adapter forwards CLI-observed tool invocations as raw
      // parts and the processor turns them into session tool parts.
      includeRawChunks: true,
      onError(error) {
        l.error("stream error", {
          error,
        })
      },
      async experimental_repairToolCall(failed) {
        const lower = failed.toolCall.toolName.toLowerCase()
        if (lower !== failed.toolCall.toolName && tools[lower]) {
          l.info("repairing tool call", {
            tool: failed.toolCall.toolName,
            repaired: lower,
          })
          return {
            ...failed.toolCall,
            toolName: lower,
          }
        }
        // Primitives Wave B (L3): a call to a deferred tool loads its family
        // for the next step and tells the model to call again.
        const deferred = tools[failed.toolCall.toolName]
          ? undefined
          : ToolFamilies.loadOnCall(input.sessionID, failed.toolCall.toolName)
        if (deferred) {
          l.info("loaded deferred tool family on call", { tool: failed.toolCall.toolName, group: deferred.group })
          return {
            ...failed.toolCall,
            input: JSON.stringify({ tool: failed.toolCall.toolName, error: deferred.message }),
            toolName: "invalid",
          }
        }
        return {
          ...failed.toolCall,
          input: JSON.stringify({
            tool: failed.toolCall.toolName,
            error: failed.error.message,
          }),
          toolName: "invalid",
        }
      },
      temperature: params.temperature,
      topP: params.topP,
      topK: params.topK,
      providerOptions: ProviderTransform.providerOptions(input.model, params.options),
      activeTools: Object.keys(tools).filter((x) => x !== "invalid"),
      tools,
      toolChoice: input.toolChoice,
      maxOutputTokens,
      abortSignal: input.abort,
      headers: {
        // Always present so subprocess/ACP drivers can resolve the session
        // even if AsyncLocalStorage is not on the doStream call stack.
        "x-gizzi-session": input.sessionID,
        // No tools this turn (allternit-api's internal completions): CLI brains
        // then run without gizzi's bridge or their own tools (loaders/subprocess.ts).
        ...(Object.keys(tools).some((name) => name !== "invalid" && name !== "StructuredOutput")
          ? {}
          : { "x-gizzi-tools-off": "1" }),
        // Subagents are off for this agent (permission task: deny): CLI brains
        // then get no subagents of their own either (loaders/subprocess.ts).
        ...(tools.task ? {} : { "x-gizzi-subagents-off": "1" }),
        // The picker's thinking level: CLI brains pass it as their own flag
        // (claude --effort, codex turn effort); API models get it as options above.
        ...(!input.small && input.user.variant ? { "x-gizzi-effort": input.user.variant } : {}),
        // Fast: the account's priority tier (allternit-api sets it only for
        // models that offer one). CLI brains pass it on (codex turn serviceTier).
        ...(!input.small && (input.user.metadata as { service_tier?: unknown } | undefined)?.service_tier === "priority"
          ? { "x-gizzi-service-tier": "priority" }
          : {}),
        // Subscription Fabric: this send's human action (D16), minted by the
        // chat bridge, and the request id that keys the task's idempotency.
        ...(Provider.isFabricModel(input.model)
          ? {
              "x-gizzi-request": input.user.id,
              ...(typeof (input.user.metadata?.subscription as any)?.action_id === "string"
                ? { "x-allternit-human-action": (input.user.metadata?.subscription as any).action_id }
                : {}),
            }
          : {}),
        // A plan answers only the person's own composer send: the chat bridge
        // marks that user message `metadata.turn: "person"` (person-plan/rules.ts).
        ...(personOnly && !input.small && (input.callType ?? "answer") === "answer" && isPersonTurn(input.user.metadata as Record<string, unknown> | undefined)
          ? { [PERSON_TURN_HEADER]: "person" }
          : {}),
        ...(input.model.providerID.startsWith("gizzi")
          ? {
              "x-gizzi-project": Instance.project.id,
              "x-gizzi-request": input.user.id,
              "x-gizzi-client": Flag.GIZZI_CLIENT,
            }
          : input.model.providerID !== "anthropic"
            ? {
                "User-Agent": `gizzi/${Installation.VERSION}`,
              }
            : undefined),
        ...input.model.headers,
        ...headers,
      },
      maxRetries: input.retries ?? 0,
      messages: [
        ...system.map(
          (x): ModelMessage => ({
            role: "system",
            content: x,
          }),
        ),
        ...projected.messages,
      ],
      model: wrapLanguageModel({
        model: language as any,
        middleware: [
          {
            specificationVersion: "v3" as const,
            async transformParams(args: { type: string; params: any }) {
              if (args.type === "stream") {
                args.params.prompt = ProviderTransform.message(args.params.prompt, input.model, options)
              }
              return args.params
            },
          } as any,
        ],
      }),
      experimental_telemetry: {
        isEnabled: cfg.experimental?.openTelemetry,
        metadata: {
          userId: cfg.username ?? "unknown",
          sessionId: input.sessionID,
        },
      },
      })
    )
  }

  async function resolveTools(input: Pick<StreamInput, "tools" | "agent" | "user">) {
    const disabled = PermissionNext.disabled(Object.keys(input.tools), input.agent.permission)
    for (const tool of Object.keys(input.tools)) {
      if (input.user.tools?.[tool] === false || disabled.has(tool)) {
        delete input.tools[tool]
      }
    }
    return input.tools
  }

  // Check if messages contain any tool-call content
  // Used to determine if a dummy tool should be added for LiteLLM proxy compatibility
  export function hasToolCalls(messages: ModelMessage[]): boolean {
    for (const msg of messages) {
      if (!Array.isArray(msg.content)) continue
      for (const part of msg.content) {
        if (part.type === "tool-call" || part.type === "tool-result") return true
      }
    }
    return false
  }

  function redactParams(input: unknown, key = ""): unknown {
    if (/(?:key|authorization|password|secret|token|cookie|credential)/i.test(key)) return "<REDACTED>"
    if (Array.isArray(input)) return input.map((value) => redactParams(value))
    if (input && typeof input === "object") {
      return Object.fromEntries(Object.entries(input).map(([name, value]) => [name, redactParams(value, name)]))
    }
    return input
  }
}
