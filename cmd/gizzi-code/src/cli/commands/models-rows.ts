import { CLOUD_BILLING_URL } from "@/shared/util/provider-error"
import type { ModelList } from "@/runtime/providers/model-list"
import type { CloudContinue } from "@/runtime/session/cloud-continue"
import { brainAccessFor, lockedNotice, offlineNotice, type BrainAccess } from "@/cli/ui/ink-app/utils/model/modelPickerModel"

export interface ModelsLine {
  /** `row` is a model, `offline` is a provider that did not answer. */
  type: "row" | "offline"
  text: string
  /** Access badge (plan / key / local / credits); the same words the picker shows. */
  access?: BrainAccess
  locked?: { reason: string; action?: string }
  current?: boolean
}

/**
 * The lines `gizzi models` prints for one provider of a section: one line per
 * visible model with its access badge and, when locked, the reason; hidden
 * rows are skipped; an offline provider is a single "<name> — offline · <fix>" line.
 */
export function formatProviderLines(
  kind: ModelList.Section["kind"],
  provider: ModelList.ProviderRows,
  billingUrl = CLOUD_BILLING_URL,
  /** Extra words for a row after its badges (e.g. "open" and the price for open-lane Cloud models). */
  extraTags: (row: ModelList.ProviderRows["models"][number]) => string[] = () => [],
): ModelsLine[] {
  const access = brainAccessFor(kind)
  if (provider.offline) {
    return [{ type: "offline", text: `${provider.name.replace(/ — offline$/, "")} — offline · ${provider.offline.fix}` }]
  }
  const lines: ModelsLine[] = []
  for (const row of provider.models) {
    if (row.hidden) continue
    const tags: string[] = []
    if (access) tags.push(access)
    if (row.default) tags.push("default")
    if (row.current) tags.push("current")
    if (provider.signedIn === false) tags.push("not signed in")
    tags.push(...extraTags(row))
    const text = row.locked
      ? `${row.ref}  ${tags.join(" ")}  locked: ${lockedNotice(row.locked, billingUrl)}`
      : `${row.ref}  ${tags.join(" ")}`
    lines.push({ type: "row", text, access, locked: row.locked, current: row.current })
  }
  return lines
}

/** A USD price per 1M tokens: "$3.00" from 1 up; under 1, up to four decimals and at least two. */
export function formatUsdPer1M(usd: number): string {
  if (usd > 0 && usd < 0.00005) return "<$0.0001"
  if (usd >= 1 || usd === 0) return `$${usd.toFixed(2)}`
  // toPrecision first: the live 0.11249999999999999 must print as $0.1125.
  const rounded = Math.round(Number(usd.toPrecision(12)) * 10000) / 10000
  if (rounded >= 1) return `$${rounded.toFixed(2)}`
  return `$${rounded.toFixed(4).replace(/0{1,2}$/, "")}`
}

/** "1,048,576", or a dash when unknown. */
export function formatContext(tokens: number | undefined): string {
  return typeof tokens === "number" && tokens > 0 ? tokens.toLocaleString("en-US") : "–"
}

/** The retail price and context of a `/v1/models` row. Only these fields are read, never an upstream one. */
export function cloudFacts(row: CloudContinue.CatalogModel | undefined) {
  const input = row?.pricing?.input_per_1m_usd
  const output = row?.pricing?.output_per_1m_usd
  return {
    pricing:
      typeof input === "number" && typeof output === "number"
        ? { input_per_1m_usd: input, output_per_1m_usd: output }
        : null,
    context: typeof row?.context_length === "number" && row.context_length > 0 ? row.context_length : null,
  }
}

/** "$3.00/$15.00 per 1M in/out" plus the context, or undefined for a row with no price. */
export function priceTag(row: CloudContinue.CatalogModel | undefined): string | undefined {
  const { pricing, context } = cloudFacts(row)
  if (!pricing) return undefined
  const price = `${formatUsdPer1M(pricing.input_per_1m_usd)}/${formatUsdPer1M(pricing.output_per_1m_usd)}`
  return `${price} per 1M in/out  ${formatContext(context ?? undefined)} ctx`
}

/**
 * The `--verbose` detail of a Cloud model: retail price and the API's context
 * in place of what gizzi's own model record holds (no cost from it is kept).
 */
export function cloudDetail(info: Record<string, any>, row: CloudContinue.CatalogModel | undefined) {
  const { pricing, context } = cloudFacts(row)
  const detail: Record<string, any> = { ...info, pricing }
  if (info.cost)
    detail.cost = {
      input: pricing?.input_per_1m_usd ?? 0,
      output: pricing?.output_per_1m_usd ?? 0,
      cache: { read: 0, write: 0 },
    }
  if (info.limit) detail.limit = { ...info.limit, context: context ?? undefined }
  else detail.context = context
  return detail
}

/** JSON rows for `gizzi models --json`: id, section, access, locked, offline, pricing, context. */
export function jsonRows(sections: ModelList.Section[], cloudRows: Map<string, CloudContinue.CatalogModel> = new Map()) {
  return sections.flatMap((s) =>
    s.providers.flatMap((p) =>
      p.offline
        ? [{ id: p.id, section: s.kind, access: brainAccessFor(s.kind) ?? null, locked: null, offline: p.offline, pricing: null, context: null }]
        : p.models
            .filter((m) => !m.hidden)
            .map((m) => ({
              id: m.ref,
              section: s.kind,
              access: brainAccessFor(s.kind) ?? null,
              locked: m.locked ?? null,
              offline: null,
              // Cloud rows take both from /v1/models; gizzi's own context there is a placeholder.
              ...(p.id === "allternit"
                ? cloudFacts(cloudRows.get(m.modelID))
                : { pricing: null, context: m.contextAssumed ? null : (m.context ?? null) }),
            })),
    ),
  )
}
