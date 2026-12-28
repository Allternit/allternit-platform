import z from "zod/v4"
import { BusEvent } from "@/shared/bus/bus-event"
import { Bus } from "@/shared/bus"
import { Session } from "@/runtime/session"
import { MessageV2 } from "@/runtime/session/message-v2"
import { SessionRetry } from "@/runtime/session/retry"
import { Config } from "@/runtime/context/config/config"
import { ProviderQuotas, type QuotaAccount, type QuotaWindow } from "@/runtime/providers/quota"
import { threadQuotaAccount } from "../drivers/thread-account"
import { SessionLimit } from "@/runtime/session/limit"
import { CloudContinue } from "@/runtime/session/cloud-continue"
import { Log } from "@/shared/util/log"

/**
 * Landing before a usage limit (P3.17). A session about to run into a
 * provider's 5-hour / weekly / rate limit — or that just hit one — pauses at
 * a clean point instead of failing, and resumes on its own when the limit
 * resets. Works for any provider gizzi can read a limit from:
 *  - quota windows (`providers/quota`: Kimi, OpenRouter, Codex, …),
 *  - a limit reply from a CLI harness ("You've hit your session limit ·
 *    resets 7:40pm (America/Chicago)"),
 *  - a rate limit with a long retry-after.
 * Switching to another model is never automatic: `resume(…, { model })` is
 * the explicit "Resume now on …", and `continueOnCloud` is the explicit
 * "Keep going on Allternit Cloud" (never switched back at the reset).
 */
export namespace SessionPause {
  const log = Log.create({ service: "session.pause" })

  export const DEFAULT_LAND_AT = 0.95
  /** Rate-limit waits shorter than this stay ordinary retries. */
  export const MIN_PAUSE_MS = 2 * 60_000
  /** Resume a little after the stated reset, so the provider has rolled over. */
  const RESET_GRACE_MS = 60_000
  const MAX_TIMER_MS = 2_147_483_647

  export type Paused = NonNullable<Session.Info["paused"]>

  export const Event = {
    Paused: BusEvent.define(
      "session.paused",
      z.object({ sessionID: z.string(), until: z.number(), limit: z.string(), reason: z.string(), providerID: z.string().optional() }),
    ),
    Resumed: BusEvent.define(
      "session.resumed",
      z.object({ sessionID: z.string(), early: z.boolean(), model: z.object({ providerID: z.string(), modelID: z.string() }).optional() }),
    ),
  }

  const timers = new Map<string, ReturnType<typeof setTimeout>>()

  // ── Reading a limit ─────────────────────────────────────────────────────

  /** Offset (ms) of `tz` from UTC at `epoch`. */
  function tzOffset(epoch: number, tz: string): number {
    const parts = new Intl.DateTimeFormat("en-US", {
      timeZone: tz,
      hourCycle: "h23",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    }).formatToParts(new Date(epoch))
    const get = (t: string) => Number(parts.find((p) => p.type === t)?.value)
    const asUTC = Date.UTC(get("year"), get("month") - 1, get("day"), get("hour"), get("minute"), get("second"))
    return asUTC - epoch
  }

  /** Wall-clock time in `tz` → epoch ms. */
  function zoned(y: number, mo: number, d: number, h: number, mi: number, tz: string): number {
    const guess = Date.UTC(y, mo, d, h, mi)
    return guess - tzOffset(guess - tzOffset(guess, tz), tz)
  }

  function validTz(tz: string | undefined): string | undefined {
    if (!tz) return
    try {
      new Intl.DateTimeFormat("en-US", { timeZone: tz })
      return tz
    } catch {
      return
    }
  }

  const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]

  /**
   * A limit stated in a reply: "…limit · resets 7:40pm (America/Chicago)",
   * "…resets Oct 3, 9am (UTC)", "Claude AI usage limit reached|1759012345",
   * "try again in 2 hours 13 minutes". Returns when it resets.
   */
  export function limitFromText(text: string, now = Date.now()): { until: number; limit: string } | undefined {
    const t = text.replace(/\s+/g, " ").trim()
    if (!/(limit|quota)/i.test(t)) return
    const label = /weekly|7-day|week/i.test(t)
      ? "weekly limit"
      : /5-hour|five-hour|session limit|5h/i.test(t)
        ? "5-hour limit"
        : /rate/i.test(t)
          ? "rate limit"
          : "usage limit"

    const epoch = t.match(/limit reached\|(\d{10,13})/i)
    if (epoch) {
      const n = Number(epoch[1])
      return { until: n < 1e12 ? n * 1000 : n, limit: label }
    }

    const inRel = t.match(/(?:try again|resets?) in\s+(?:(\d+)\s*h(?:ours?|rs?)?)?[\s,]*(?:(\d+)\s*m(?:in(?:ute)?s?)?)?/i)
    if (inRel && (inRel[1] || inRel[2])) {
      return { until: now + (Number(inRel[1] ?? 0) * 60 + Number(inRel[2] ?? 0)) * 60_000, limit: label }
    }

    const at = t.match(
      /(?:resets?|try again)(?: at| on)?\s+(?:([A-Za-z]{3})[a-z]*\.? (\d{1,2}),?\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?(?:\s*\(([^)]+)\))?/i,
    )
    if (!at) return
    const tz = validTz(at[6]?.trim()) ?? Intl.DateTimeFormat().resolvedOptions().timeZone
    let hour = Number(at[3])
    const minute = Number(at[4] ?? 0)
    const meridiem = at[5]?.toLowerCase()
    if (meridiem === "pm" && hour < 12) hour += 12
    if (meridiem === "am" && hour === 12) hour = 0
    if (hour > 23 || minute > 59) return

    const off = tzOffset(now, tz)
    const local = new Date(now + off)
    let y = local.getUTCFullYear()
    let mo = local.getUTCMonth()
    let d = local.getUTCDate()
    if (at[1] && at[2]) {
      const m = MONTHS.indexOf(at[1].toLowerCase())
      if (m >= 0) {
        mo = m
        d = Number(at[2])
        if (mo < local.getUTCMonth() - 6) y += 1
      }
    }
    let until = zoned(y, mo, d, hour, minute, tz)
    if (!at[1] && until <= now) until = zoned(y, mo, d + 1, hour, minute, tz)
    return until > now ? { until, limit: label } : undefined
  }

  async function landAt(): Promise<number> {
    const cfg = await Config.get()
    return cfg.limits?.land_at ?? DEFAULT_LAND_AT
  }

  /** A provider window that is (nearly) used up, with when it resets. */
  export async function quotaLanding(providerID: string, account?: QuotaAccount): Promise<{ until: number; limit: string } | undefined> {
    const result = await ProviderQuotas.get(providerID, account).catch(() => undefined)
    if (result?.status !== "ok") return
    return windowsLanding(result.quota.source, result.quota.windows, await landAt())
  }

  export function windowsLanding(source: string, windows: QuotaWindow[], threshold: number, now = Date.now()) {
    const hit = windows
      .filter((w) => w.usedRatio >= threshold && w.resetAt && Date.parse(w.resetAt) > now)
      .sort((a, b) => Date.parse(b.resetAt!) - Date.parse(a.resetAt!))[0]
    if (!hit) return
    return { until: Date.parse(hit.resetAt!), limit: `${source} ${hit.label.toLowerCase()} limit` }
  }

  /** A finished turn that ran into a limit: its reply or its error. */
  export function limitFromTurn(message: MessageV2.WithParts | undefined, now = Date.now()) {
    const info = message?.info
    if (!info || info.role !== "assistant") return
    const text = message!.parts
      .filter((p): p is MessageV2.TextPart => p.type === "text")
      .map((p) => p.text)
      .join(" ")
    const stated = text.length < 600 ? limitFromText(text, now) : undefined
    if (stated) return { ...stated, reason: "limit_hit" as const }
    const err = info.error
    if (err && MessageV2.APIError.isInstance(err)) {
      const msg = `${err.data.message ?? ""} ${String(err.data.responseBody ?? "")}`
      const fromBody = limitFromText(msg, now)
      if (fromBody) return { ...fromBody, reason: "limit_hit" as const }
      if (/rate.?limit|429|too many requests/i.test(msg) || err.data.statusCode === 429) {
        const wait = SessionRetry.delay(1, err)
        if (wait >= MIN_PAUSE_MS) return { until: now + wait, limit: "rate limit", reason: "rate_limit" as const }
      }
    }
    return
  }

  // ── Pausing and resuming ────────────────────────────────────────────────

  export function isPaused(session: Session.Info, now = Date.now()): boolean {
    return Boolean(session.paused && session.paused.until > now)
  }

  /**
   * Pause until `p.until`. `landing.state` says how the turn ended for the
   * limit strip: "wrapped" when it wrapped up cleanly mid-turn, "paused"
   * (default) when it was held before running or cut off by the limit.
   */
  export function pause(
    sessionID: string,
    p: Omit<Paused, "at" | "suggest" | "cloud">,
    landing: { state: "wrapped" | "paused"; window?: QuotaWindow } = { state: "paused" },
  ) {
    const paused: Paused = { ...p, at: Date.now() }
    Session.setPaused({ sessionID, paused })
    SessionLimit.landed(sessionID, paused, landing.state, landing.window)
    schedule(sessionID, paused)
    Bus.publish(Event.Paused, { sessionID, until: paused.until, limit: paused.limit, reason: paused.reason, providerID: paused.providerID })
    log.info("paused before a limit", { sessionID, until: new Date(paused.until).toISOString(), limit: paused.limit })
    // One after the other: both add to the same `paused` record.
    void offerAlternative(sessionID, paused)
      .catch((error) => log.warn("no alternative model offered", { sessionID, error }))
      .then(() => offerCloud(sessionID, paused))
      .catch((error) => log.warn("no Cloud offer", { sessionID, error }))
    return paused
  }

  export type Suggestion = NonNullable<Paused["suggest"]>

  /** A candidate model and how much of its tightest window is left (null = unknown). */
  export interface Candidate {
    providerID: string
    modelID: string
    label: string
    headroom: number | null
  }

  /**
   * Rank models to continue on: the configured order first, then connected
   * models with the most limit left, then connected models whose limits
   * can't be read. Anything at or past the landing threshold is out.
   */
  export function rankCandidates(candidates: Candidate[], preferred: string[], landAt: number): Candidate[] {
    const usable = candidates.filter((c) => c.headroom === null || c.headroom > 1 - landAt)
    const rank = (c: Candidate) => {
      const i = preferred.indexOf(`${c.providerID}/${c.modelID}`)
      const j = preferred.indexOf(c.providerID)
      return i >= 0 ? i : j >= 0 ? j + 0.5 : Number.POSITIVE_INFINITY
    }
    return usable.sort(
      (a, b) =>
        rank(a) - rank(b) ||
        (b.headroom ?? -1) - (a.headroom ?? -1) ||
        a.providerID.localeCompare(b.providerID),
    )
  }

  async function candidates(excludeProviderID: string | undefined, sessionID?: string): Promise<Candidate[]> {
    const { Provider } = await import("@/runtime/providers/provider")
    const providers = (await Provider.list()) as Record<string, { name?: string; models?: Record<string, any> }>
    const out: Candidate[] = []
    for (const [providerID, provider] of Object.entries(providers)) {
      if (providerID === excludeProviderID || providerID === "auto") continue
      const models = Object.values(provider.models ?? {})
      if (models.length === 0) continue
      const best = Provider.sort(models as any)[0] as { id: string; name?: string }
      // Room left on the account this thread would use there, not on another login.
      const whose = sessionID ? await threadQuotaAccount(sessionID, providerID) : {}
      if ("unavailable" in whose) continue
      const quota = await ProviderQuotas.get(providerID, whose.account).catch(() => undefined)
      if (quota && quota.status !== "ok" && quota.status !== "unsupported") continue
      const headroom =
        quota?.status === "ok" && quota.quota.windows.length > 0
          ? 1 - Math.max(...quota.quota.windows.map((w) => w.usedRatio))
          : null
      out.push({ providerID, modelID: best.id, label: `${provider.name ?? providerID} · ${best.name ?? best.id}`, headroom })
    }
    return out
  }

  /** The model with the most limit left, per `limits.fallback_models` and the providers' quotas. */
  export async function suggestAlternative(excludeProviderID: string | undefined, sessionID?: string): Promise<Suggestion | undefined> {
    const cfg = await Config.get()
    const preferred = cfg.limits?.fallback_models ?? []
    const pool = await candidates(excludeProviderID, sessionID)
    // A configured model on a connected provider that isn't the model's default.
    for (const ref of preferred) {
      const slash = ref.indexOf("/")
      if (slash <= 0) continue
      const providerID = ref.slice(0, slash)
      const modelID = ref.slice(slash + 1)
      const base = pool.find((c) => c.providerID === providerID)
      if (base && base.modelID !== modelID) pool.push({ ...base, modelID, label: `${base.label.split(" · ")[0]} · ${modelID}` })
    }
    const best = rankCandidates(pool, preferred, cfg.limits?.land_at ?? DEFAULT_LAND_AT)[0]
    if (!best) return
    return { providerID: best.providerID, modelID: best.modelID, label: best.label, ...(best.headroom !== null ? { headroom: best.headroom } : {}) }
  }

  /**
   * After pausing: find where the work could continue. `limits.fallback`:
   * "suggest" (default) offers it as "Resume now on …"; "auto" switches to
   * it right away; "off" does neither.
   */
  async function offerAlternative(sessionID: string, paused: Paused) {
    const mode = (await Config.get()).limits?.fallback ?? "suggest"
    // Another model doesn't help a spending limit.
    if (mode === "off" || paused.reason === "budget" || paused.reason === "budget-check-failed") return
    const suggest = await suggestAlternative(paused.providerID, sessionID)
    if (!suggest) return
    const current = await Session.get(sessionID).catch(() => undefined)
    if (!current?.paused || current.paused.at !== paused.at) return
    if (mode === "auto") {
      log.info("switching to the model with the most limit left", { sessionID, to: `${suggest.providerID}/${suggest.modelID}` })
      await resume(sessionID, { model: { providerID: suggest.providerID, modelID: suggest.modelID } })
      return
    }
    Session.setPaused({ sessionID, paused: { ...current.paused, suggest } })
  }

  /** The model the session was running on when it paused (its last turn's). */
  async function pausedModel(sessionID: string) {
    const msgs = await MessageV2.filterCompacted(MessageV2.stream(sessionID))
    return (msgs.findLast((m) => m.info.role === "user")?.info as MessageV2.User | undefined)?.model
  }

  /** Whether "Keep going on Allternit Cloud" applies to this pause at all. */
  function cloudApplies(paused: Paused): boolean {
    // Cloud's own limit, and spending limits, aren't helped by more Cloud.
    return paused.providerID !== CloudContinue.PROVIDER_ID && paused.reason !== "budget" && paused.reason !== "budget-check-failed"
  }

  /**
   * After pausing on the user's own subscription: offer to keep going on
   * Allternit Cloud (the model it would use and the account's funds). Only
   * an offer; the switch is `continueOnCloud`, on the user's tap.
   */
  async function offerCloud(sessionID: string, paused: Paused) {
    if (!cloudApplies(paused)) return
    const model = await pausedModel(sessionID)
    const cloud = await CloudContinue.offer(model?.providerID === CloudContinue.PROVIDER_ID ? undefined : model?.modelID)
    if (!cloud) return
    const current = await Session.get(sessionID).catch(() => undefined)
    if (!current?.paused || current.paused.at !== paused.at) return
    Session.setPaused({ sessionID, paused: { ...current.paused, cloud } })
  }

  export type CloudResult =
    | { resumed: true; cloud: CloudContinue.Offer }
    | { resumed: false; reason: "not_paused" | "not_applicable" | "signed_out" }
    | { resumed: false; reason: "no_funds" | "checked"; cloud: CloudContinue.Offer }

  /**
   * "Keep going on Allternit Cloud" (the user's tap): re-read the Cloud
   * offer, and with funds left switch the session to `allternit/<model>` for
   * the following turns, clear the pause and continue, leaving a note in the
   * transcript. With no funds it only refreshes the offer (the client sends
   * the user to add credits). `check` refreshes without switching.
   */
  export async function continueOnCloud(
    sessionID: string,
    opts: {
      check?: boolean
      fetch?: (url: string, init?: RequestInit) => Promise<Response>
      /** Tests only: stands in for `resume`. */
      resume?: typeof resume
    } = {},
  ): Promise<CloudResult & { done?: Promise<unknown> }> {
    const session = await Session.get(sessionID)
    const paused = session.paused
    if (!paused) return { resumed: false, reason: "not_paused" }
    if (!cloudApplies(paused)) return { resumed: false, reason: "not_applicable" }
    const model = await pausedModel(sessionID)
    const cloud = await CloudContinue.offer(model?.providerID === CloudContinue.PROVIDER_ID ? undefined : model?.modelID, opts.fetch)
    if (!cloud) {
      const { cloud: _gone, ...rest } = paused
      Session.setPaused({ sessionID, paused: rest })
      return { resumed: false, reason: "signed_out" }
    }
    if (opts.check || cloud.funds.kind === "none") {
      Session.setPaused({ sessionID, paused: { ...paused, cloud } })
      return { resumed: false, reason: opts.check ? "checked" : "no_funds", cloud }
    }
    log.info("continuing on Allternit Cloud", { sessionID, model: cloud.modelID, limit: paused.limit })
    const done = (opts.resume ?? resume)(sessionID, {
      model: { providerID: CloudContinue.PROVIDER_ID, modelID: cloud.modelID },
      note: { text: CloudContinue.note(cloud.label, paused.limit), cloudContinue: { modelID: cloud.modelID, label: cloud.label, limit: paused.limit, from: paused.providerID } },
    })
    done.catch((error) => log.warn("continuing on Cloud failed", { sessionID, error }))
    return { resumed: true, cloud, done }
  }

  function schedule(sessionID: string, paused: Paused) {
    clearTimeout(timers.get(sessionID))
    const wait = Math.max(0, paused.until + RESET_GRACE_MS - Date.now())
    const timer = setTimeout(() => void wake(sessionID), Math.min(wait, MAX_TIMER_MS))
    ;(timer as { unref?: () => void }).unref?.()
    timers.set(sessionID, timer)
  }

  /** Timer fired: check the limit really reset, then resume. */
  async function wake(sessionID: string) {
    timers.delete(sessionID)
    if ((await Config.get()).limits?.auto_resume === false) return
    const session = await Session.get(sessionID).catch(() => undefined)
    if (!session?.paused) return
    if (session.paused.until + RESET_GRACE_MS > Date.now()) return schedule(sessionID, session.paused)
    const whose = session.paused.providerID ? await threadQuotaAccount(sessionID, session.paused.providerID) : undefined
    if (session.paused.providerID && whose && !("unavailable" in whose)) {
      const still = await quotaLanding(session.paused.providerID, whose.account)
      if ((await Session.get(sessionID)).paused?.at !== session.paused.at) return
      if (still && still.until > Date.now()) {
        Session.setPaused({ sessionID, paused: { ...session.paused, until: still.until } })
        return schedule(sessionID, { ...session.paused, until: still.until })
      }
    }
    await resume(sessionID, { expectedPauseAt: session.paused.at }).catch((error) => log.warn("automatic resume failed", { sessionID, error }))
  }

  /**
   * Resume a paused session: run the held turn, or tell the model to carry
   * on. `model` is the explicit "Resume now on …" (early, other provider).
   */
  export async function resume(
    sessionID: string,
    opts: {
      model?: { providerID: string; modelID: string }
      expectedPauseAt?: number
      /** A visible note for the transcript, sent with the continue prompt (Keep going on Cloud). */
      note?: ResumeNote
    } = {},
  ) {
    const session = await Session.get(sessionID)
    if (!session.paused || (opts.expectedPauseAt !== undefined && session.paused.at !== opts.expectedPauseAt)) return
    clearTimeout(timers.get(sessionID))
    timers.delete(sessionID)
    const early = Boolean(session.paused && session.paused.until > Date.now())
    if (session.paused) Session.setPaused({ sessionID, paused: null })
    SessionLimit.clear(sessionID)
    Bus.publish(Event.Resumed, { sessionID, early, ...(opts.model ? { model: opts.model } : {}) })

    const msgs = await MessageV2.filterCompacted(MessageV2.stream(sessionID))
    const last = msgs.at(-1)
    const lastUser = msgs.findLast((m) => m.info.role === "user")?.info as MessageV2.User | undefined
    if (!lastUser) return
    const { SessionPrompt } = await import("@/runtime/session/prompt")
    const model = opts.model ?? lastUser.model
    if (last?.info.role === "user" && !opts.model) {
      // The held turn never ran: run it now.
      return SessionPrompt.loop({ sessionID })
    }
    return SessionPrompt.prompt({
      sessionID,
      agent: lastUser.agent,
      model,
      ...(lastUser.system ? { system: lastUser.system } : {}),
      parts: continueParts({ note: opts.note, early, model }),
    })
  }

  type ResumeNote = { text: string; cloudContinue: Record<string, unknown> }

  /**
   * What a resumed session is told: the visible Cloud note (when it kept
   * going on Allternit Cloud) and the synthetic "carry on" prompt.
   */
  export function continueParts(input: { note?: ResumeNote; early: boolean; model: { providerID: string; modelID: string } }) {
    const carryOn = "Carry on where you left off; don't repeat finished work."
    return [
      ...(input.note ? [{ type: "text" as const, text: input.note.text, metadata: { cloudContinue: input.note.cloudContinue } }] : []),
      {
        type: "text" as const,
        synthetic: true,
        text: input.note
          ? carryOn
          : input.early
            ? `Continuing on ${input.model.providerID}/${input.model.modelID} before the limit reset. ${carryOn}`
            : "The usage limit has reset. Continue where you left off; don't repeat finished work.",
      },
    ]
  }

  /** Re-arm timers for sessions that were paused before gizzi restarted. */
  export function restore() {
    for (const session of Session.listPaused()) {
      if (session.paused) schedule(session.id, session.paused)
    }
  }

  /** Tests only. */
  export function clearTimers() {
    for (const t of timers.values()) clearTimeout(t)
    timers.clear()
  }

  export function scheduled(sessionID: string): boolean {
    return timers.has(sessionID)
  }
}
