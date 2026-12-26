/**
 * The signed-in Allternit account as Desktop shows it: the plan (Free, Plus,
 * Max, Ultra), the credit balance and the monthly meter. One read of
 * `GET /api/v1/me/usage` on Allternit Cloud (the same route Desktop's shell
 * meter uses); it costs nothing and runs no model. Credentials, in order:
 * ALLTERNIT_API_TOKEN, ALLTERNIT_API_KEY, then this computer's `gizzi login`
 * device token. A source that is missing or rejected yields `signed-out`,
 * never a made-up plan.
 */
import { cloudOrigin } from '@/runtime/providers/discovery/allternit-cloud'
import { CloudContinue } from '@/runtime/session/cloud-continue'
import { cloudCreditsDisclosure } from '@/shared/util/provider-error'

/** Who bills the plan. Absent = the server did not say (treated as Stripe/web). */
export type BillingProvider = 'stripe' | 'apple' | 'google'

export type AllternitAccount = {
  /** Plan id: free, plus, super (shown as Max), ultra. */
  plan: string
  /** Display name from the server: Free, Plus, Max, Ultra. */
  label: string
  status: string
  /** Credit balance in USD. */
  credits: number
  /** A paid plan's monthly grant, USD (0 on Free: Free includes no Cloud usage). */
  monthlyLimit: number
  monthlyUsed: number
  resetsAt?: string
  monthToDateUsd: number
  /** `cloud_models`: whether Cloud models may run. Absent = the server sent none (not locked). */
  cloudModels?: CloudContinue.Entitlement
  /** `open_models`: Allternit Open entitlement and allowance. Absent = the server sent none. */
  openModels?: CloudContinue.OpenEntitlement
  /** `billing_provider` from `GET /api/v1/billing/subscription`. Absent on older servers or Free. */
  billingProvider?: BillingProvider
}

export type AccountResult =
  | { status: 'ok'; account: AllternitAccount }
  | { status: 'signed-out'; message: string }
  | { status: 'error'; message: string }

const CACHE_MS = 60_000
let cache: { at: number; result: AccountResult } | undefined
let inflight: Promise<AccountResult> | undefined
const listeners = new Set<() => void>()

function num(value: unknown): number {
  const n = typeof value === 'string' ? Number(value) : value
  return typeof n === 'number' && Number.isFinite(n) ? n : 0
}

export function parseAccountUsage(payload: unknown): AllternitAccount | undefined {
  if (!payload || typeof payload !== 'object') return undefined
  const p = payload as Record<string, unknown>
  if (typeof p.plan !== 'string') return undefined
  const plan = p.plan.toLowerCase()
  // The Max plan keeps the id `super` (cloud-api billing_subscriptions.rs).
  const fallback = plan === 'super' ? 'Max' : plan.charAt(0).toUpperCase() + plan.slice(1)
  return {
    plan,
    label: typeof p.label === 'string' && p.label ? p.label : fallback,
    status: typeof p.status === 'string' ? p.status : 'none',
    credits: num(p.credits),
    // Named weekly* on the wire, but they carry the monthly grant.
    monthlyLimit: num(p.weeklyLimit),
    monthlyUsed: num(p.weeklyUsed),
    resetsAt: typeof p.resetsAt === 'string' ? p.resetsAt : undefined,
    monthToDateUsd: num(p.monthToDateUsageUsd),
    cloudModels: CloudContinue.entitlementFrom(p),
    openModels: CloudContinue.openEntitlementFrom(p),
  }
}

/** `billing_provider` from a `/billing/subscription` payload, or undefined. */
export function parseBillingProvider(payload: unknown): BillingProvider | undefined {
  const v = payload && typeof payload === 'object' ? (payload as Record<string, unknown>).billing_provider : undefined
  return v === 'stripe' || v === 'apple' || v === 'google' ? v : undefined
}

/** True when the plan is billed by Apple or Google, so web checkout cannot change it. */
export function isStoreBilled(account: Pick<AllternitAccount, 'billingProvider'>): boolean {
  return account.billingProvider === 'apple' || account.billingProvider === 'google'
}

/** "Apple, manage in App Store subscriptions" / "Google, manage in Google Play subscriptions". */
export function storeBilledNote(provider: 'apple' | 'google'): string {
  return provider === 'apple'
    ? 'billed by Apple, manage in App Store subscriptions'
    : 'billed by Google, manage in Google Play subscriptions'
}

/** The Cloud entitlement of the signed-in account, or undefined (signed out, unreachable, or none sent = not locked). */
export async function cloudEntitlement(opts: { fetchImpl?: typeof fetch } = {}): Promise<CloudContinue.Entitlement | undefined> {
  const result = await getAllternitAccount(opts).catch(() => undefined)
  return result?.status === 'ok' ? result.account.cloudModels : undefined
}

/** The Allternit Open entitlement of the signed-in account, or undefined (none sent = not locked). */
export async function openEntitlement(opts: { fetchImpl?: typeof fetch } = {}): Promise<CloudContinue.OpenEntitlement | undefined> {
  const result = await getAllternitAccount(opts).catch(() => undefined)
  return result?.status === 'ok' ? result.account.openModels : undefined
}

async function credentials(): Promise<string[]> {
  const env = [process.env.ALLTERNIT_API_TOKEN, process.env.ALLTERNIT_API_KEY]
  let device: string | undefined
  try {
    const { Pairing } = await import('@/runtime/services/pairing/pairing')
    const stored = await Pairing.load().catch(() => undefined)
    device = Pairing.tokenUsable(stored) ? stored.deviceToken : undefined
  } catch {}
  return [...new Set([...env, device].map(v => (v ?? '').trim()).filter(Boolean))]
}

async function read(fetchImpl: typeof fetch = fetch): Promise<AccountResult> {
  const tokens = await credentials()
  if (tokens.length === 0) {
    return { status: 'signed-out', message: 'Not signed in to Allternit. Run `gizzi login` to see your plan and credits.' }
  }
  let rejected = 0
  for (const token of tokens) {
    const res = await fetchImpl(`${cloudOrigin()}/api/v1/me/usage`, {
      headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' },
      signal: AbortSignal.timeout(8000),
    }).catch(() => undefined)
    if (res?.status === 401 || res?.status === 403) {
      rejected++
      continue
    }
    if (!res?.ok) continue
    const account = parseAccountUsage(await res.json().catch(() => undefined))
    if (account) {
      // Who bills the plan. Best effort: a failure here leaves it unknown (web).
      if (account.plan !== 'free') {
        const sub = await fetchImpl(`${cloudOrigin()}/api/v1/billing/subscription`, {
          headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' },
          signal: AbortSignal.timeout(5000),
        }).catch(() => undefined)
        if (sub?.ok) account.billingProvider = parseBillingProvider(await sub.json().catch(() => undefined))
      }
      return { status: 'ok', account }
    }
  }
  if (rejected === tokens.length) {
    return { status: 'signed-out', message: 'Allternit rejected the saved sign-in. Run `gizzi login` again.' }
  }
  return { status: 'error', message: "Couldn't reach Allternit to read your plan." }
}

/** The account, cached 60 s; concurrent callers share one request. */
export async function getAllternitAccount(opts: { fresh?: boolean; fetchImpl?: typeof fetch } = {}): Promise<AccountResult> {
  if (!opts.fresh && cache && Date.now() - cache.at < CACHE_MS) return cache.result
  inflight ??= read(opts.fetchImpl).then(result => {
    cache = { at: Date.now(), result }
    inflight = undefined
    for (const l of listeners) l()
    return result
  })
  return inflight
}

/** Last read, without fetching (for the footer chip). */
export function peekAllternitAccount(): AccountResult | undefined {
  return cache?.result
}

export function onAllternitAccountChange(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Test hook. */
export function resetAllternitAccountCache(): void {
  cache = undefined
  inflight = undefined
}

export function formatUsd(value: number): string {
  return `$${value.toFixed(2)}`
}

/** Footer chip: the credit balance, e.g. "credits $41.20". */
export function creditsChip(result: AccountResult | undefined): string | null {
  if (result?.status !== 'ok') return null
  return `credits ${formatUsd(result.account.credits)}`
}

/** `/usage` and Settings › Usage lines for the account. */
export function accountLines(result: AccountResult, bar: (ratio: number) => string, resetsIn: (iso?: string) => string | undefined): string[] {
  const lines = ['Allternit account']
  if (result.status !== 'ok') {
    lines.push(`  ${result.message}`)
    return lines
  }
  const a = result.account
  const paid = a.plan !== 'free'
  const statusNote = paid && a.status && a.status !== 'active' && a.status !== 'none' ? ` (${a.status})` : ''
  const storeNote = paid && (a.billingProvider === 'apple' || a.billingProvider === 'google') ? ` (${storeBilledNote(a.billingProvider)})` : ''
  lines.push(`  Plan:      ${a.label}${statusNote}${storeNote}`)
  lines.push(`  Credits:   ${formatUsd(a.credits)} Cloud balance`)
  if (a.monthlyLimit > 0) {
    const ratio = Math.min(1, Math.max(0, a.monthlyUsed / a.monthlyLimit))
    const resets = resetsIn(a.resetsAt)
    lines.push(
      `  Monthly  ${bar(ratio)}  ${formatUsd(a.monthlyUsed)} of ${formatUsd(a.monthlyLimit)}${resets ? ` · resets in ${resets}` : ''}`,
    )
  }
  if (a.openModels) lines.push(`  ${CloudContinue.openUsageLine(a.openModels)}`)
  if (a.cloudModels && !a.cloudModels.allowed) lines.push(`  Cloud models: ${cloudCreditsDisclosure(a.cloudModels.reason)}`)
  lines.push(`  This month: ${formatUsd(a.monthToDateUsd)} spent from credits`)
  if (!paid) lines.push('  Plans: Plus, Max, Ultra · https://ai.allternit.com/settings/billing')
  return lines
}

/** Explicit /usage year request. Never fall through to a second identity. */
export async function yearInReview(args: string): Promise<string> {
  const current = new Date().getUTCFullYear()
  const year = Number(args.trim().split(/\s+/)[1] ?? current)
  if (!/^year(?:\s+\d{4})?$/.test(args.trim()) || ![current, current - 1].includes(year)) {
    return `Use /usage year ${current} or /usage year ${current - 1}.`
  }
  const [token] = await credentials()
  if (!token) return 'Run gizzi login to see your year.'
  const origin = cloudOrigin()
  const read = async (path: string) => {
    const res = await fetch(`${origin}/api/v1/${path}`, {
      headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' },
      signal: AbortSignal.timeout(8000), cache: 'no-store',
    })
    if (!res.ok) throw new Error('usage unavailable')
    return res.json()
  }
  try {
    const { user } = await read('me') as { user: { id: string; organization_id: string } }
    if (!user.id || !user.organization_id) return 'Select an active organization to review your year.'
    type Day = { day: string; calls: number; tokens: number }
    const data = await read(`usage/year?year=${year}`) as {
      year: number; user_id: string; organization_id: string; days: Day[]
    }
    if (data.year !== year || data.user_id !== user.id || data.organization_id !== user.organization_id ||
        !Array.isArray(data.days) || data.days.some(d => !/^\d{4}-\d{2}-\d{2}$/.test(d.day) ||
          !d.day.startsWith(year + '-') || !Number.isSafeInteger(d.calls) || !Number.isSafeInteger(d.tokens))) {
      return 'Unable to confirm recorded activity for this workspace.'
    }
    if (!data.days.length) return `No recorded activity in this workspace in ${year}.`
    const peak = data.days.reduce((a, b) => b.calls > a.calls ? b : a)
    return [
      `A://TERNIT · ${year} in review · your recorded activity in this workspace (UTC)`,
      `${data.days.length} active days · ${data.days.reduce((n, d) => n + d.calls, 0)} calls`,
      `${data.days.reduce((n, d) => n + d.tokens, 0)} input + output tokens`,
      `Busiest day · ${peak.day} (${peak.calls} calls)`,
    ].join('\n')
  } catch {
    return 'Year unavailable. Check your sign-in and connection, then retry /usage year.'
  }
}
