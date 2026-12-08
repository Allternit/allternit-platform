import { createHash } from 'node:crypto'

/** Stable internal descriptor. No connection config, credentials or digest is model output. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`
  if (value && typeof value === 'object') return `{${Object.keys(value).filter(key => (value as Record<string, unknown>)[key] !== undefined).sort().map(key => `${JSON.stringify(key)}:${canonical((value as Record<string, unknown>)[key])}`).join(',')}}`
  return JSON.stringify(value) ?? 'null'
}
export function toolEndpointFingerprint(config: unknown): string {
  return createHash('sha256').update(canonical(config)).digest('hex')
}
