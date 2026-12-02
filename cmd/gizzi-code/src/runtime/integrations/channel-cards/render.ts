/** Runs the compiled Lang through @openuidev/channels. Telemetry stays off (CONTRACT.md §6). */
import type { ChannelCardRenderInput, ChannelCardRenderOutput, ChannelProvider } from "../artifacts/answer-contract"
import { CHANNEL_PROVIDERS } from "../artifacts/answer-contract"
import { compileChannelLang, DEFAULT_WEB_URL } from "./compile"

export type RenderInput = ChannelCardRenderInput & { webUrl?: string }

export async function renderChannelCard(provider: ChannelProvider, input: RenderInput): Promise<ChannelCardRenderOutput> {
  if (!CHANNEL_PROVIDERS.includes(provider)) throw new Error(`unknown provider: ${provider}`)
  process.env.DO_NOT_TRACK = "1"
  delete process.env.OPENUI_RUNTIME_TELEMETRY_ENABLED
  const { createEngine } = await import("@openuidev/channels")
  const mod: any = await import(`@openuidev/channels/${provider}`)
  const channel = mod[`${provider}Channel`] ?? mod[Object.keys(mod).find((k) => /Channel$/.test(k)) ?? ""]
  if (!channel) throw new Error(`no channel export for ${provider}`)
  const engine = createEngine(channel, { quiet: true })
  const state = (input.state ?? {}) as Record<string, any>
  const langSource = compileChannelLang(provider, input.envelope, state, input.webUrl ?? DEFAULT_WEB_URL)
  const i = input.interaction
  const r: any = i && (i.actionId || i.patch || i.value !== undefined)
    ? await engine.applyInteraction(langSource, state, i as any)
    : await engine.renderState(langSource, state)
  return {
    output: r.output,
    text: r.text ?? "",
    actionMap: r.actionMap ?? {},
    charts: r.charts ?? [],
    forms: r.forms ?? {},
    state: r.state ?? state,
    langSource,
  }
}
