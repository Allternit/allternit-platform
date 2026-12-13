/** Ink's registry is bound to the canonical transcript path, never a native ses_ alias. */
import { mkdir, readFile, rename, stat, writeFile } from 'fs/promises'
import { dirname } from 'path'
import { randomUUID } from 'crypto'
import { z } from 'zod/v4'
import { Guidance } from '@/runtime/session/guidance'
import { getSessionId } from '../bootstrap/state'
import { getTranscriptPath } from './sessionStorage'
import { lock, check } from './lockfile'

// Reuse the native validated envelope and transition rules without mapping an
// Ink UUID into native storage or calling native Session APIs.
export const GuidanceMode = Guidance.Mode
export type GuidanceMode = Guidance.Mode
export const InkGuidanceState = Guidance.State
export type InkGuidanceState = Guidance.State
const RecordSchema = z.object({
  version: z.literal(1), sessionID: z.string(), transcript: z.string(),
  leanProtocol: z.literal('command-ipc-v1').optional(),
  started: z.boolean(), scope: z.string().uuid(), state: InkGuidanceState,
})
type Record = z.infer<typeof RecordSchema>
const active = new Set<string>()
let launchMode: GuidanceMode | undefined
/** Launcher compatibility: native HTTP transport is not Ink's execution state.
 * Keep the copied app's setup call valid; all operations bind to its transcript.
 */
export function configureGuidanceClient(_url: string | undefined, _fetcher: typeof fetch) {}
export function setLaunchGuidance(mode: unknown) { launchMode = GuidanceMode.parse(mode) }
function binding() {
  const sessionID = getSessionId()
  if (!/^(?:[0-9a-f-]{36}|ses_[a-zA-Z0-9]+)$/i.test(sessionID)) throw new Error('Invalid Ink session identity')
  return { sessionID, transcript: getTranscriptPath() }
}
async function transact<T>(fn: (record: Record) => T | Promise<T>): Promise<T> {
  const identity = binding()
  const path = `${identity.transcript}.guidance.json`
  await mkdir(dirname(path), { recursive: true })
  const release = await lock(path, { realpath: false, retries: { retries: 20, minTimeout: 10, maxTimeout: 100 } })
  try {
    let record: Record
    try {
      record = RecordSchema.parse(JSON.parse(await readFile(path, 'utf8')))
      if (record.sessionID !== identity.sessionID || record.transcript !== identity.transcript) throw new Error('Ink Guidance registry identity mismatch')
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      const retained = await stat(identity.transcript).then(async s => {
        if (s.size > 50 * 1024 * 1024) return true // unknown legacy history: fail closed
        const text = await readFile(identity.transcript, 'utf8')
        return text.split('\n').filter(Boolean).some(line => {
          const entry = JSON.parse(line)
          return entry.type === 'assistant' || entry.type === 'system' && entry.subtype === 'compact_boundary'
        })
      }, e => {
        if (e.code !== 'ENOENT') throw e
        return false
      })
      record = { ...identity, version: 1, leanProtocol: 'command-ipc-v1', scope: randomUUID(), started: retained,
        state: { version: 1, requested: 'full', effective: 'full', status: 'active', revision: 0,
          reason: 'default_full', context: retained ? 'retained' : 'fresh', actualHarness: 'gizzi-ink' } }
    }
    const result = await fn(record)
    const temporary = `${path}.${randomUUID()}.tmp`
    await writeFile(temporary, JSON.stringify(RecordSchema.parse(record)), { mode: 0o600 })
    await rename(temporary, path)
    return result
  } finally { await release() }
}
function select(record: Record, mode: GuidanceMode, busy = active.has(record.transcript)) {
  const state = record.state
  state.requested = mode
  state.revision++
  if (state.status === 'unsupported') {
    state.pending = mode
    state.reason = 'external_harness'; state.nextAction = 'native_session'
    return
  }
  const next = Guidance.transition({ state: { ...state, revision: state.revision - 1 }, started: record.started, profile: state.effective }, mode, busy)
  record.state = { ...next.state, actualHarness: state.actualHarness ?? 'gizzi-ink' }

}
function requireCurrentLeanPrefix(record: Record) {
  if (record.state.status === 'unsupported' || record.state.context === 'external' || !record.started || record.state.effective !== 'lean' || record.leanProtocol === 'command-ipc-v1') return false
  if (record.state.reason !== 'tool_prefix_changed') record.state.revision++
  record.state = { ...record.state, status: 'pending', reason: 'tool_prefix_changed', context: 'retained', pending: record.state.requested, nextAction: 'new_session' }
  return true
}
export async function sessionGuidance(sessionID: string, mode?: GuidanceMode): Promise<InkGuidanceState> {
  if (sessionID !== getSessionId()) throw new Error('Guidance only controls the active Ink transcript')
  return transact(async record => {
    const busy = active.has(record.transcript) || await check(`${record.transcript}.guidance-turn`, { realpath: false })
    if (launchMode) { select(record, launchMode, busy); launchMode = undefined }
    if (mode) select(record, GuidanceMode.parse(mode), busy)
    else if (record.state.status === 'pending' && !busy) {
      select(record, record.state.requested)
    }
    requireCurrentLeanPrefix(record)
    return { ...record.state }
  })
}
/** Freeze selection before the first request; caller releases on every exit. */
export async function beginInkGuidance(retained: boolean, external: boolean) {
  const transcriptPath = binding().transcript
  await mkdir(dirname(transcriptPath), { recursive: true })
  const releaseTurn = await lock(`${transcriptPath}.guidance-turn`, { realpath: false, retries: 0 })
  try { return await transact(record => {
    if (retained) { record.started = true; if (record.state.context !== 'external') record.state.context = 'retained' }
    if (launchMode) { select(record, launchMode); launchMode = undefined }
    if (external) {
      if (record.state.status !== 'unsupported' || record.state.actualHarness !== 'external-cli') record.state.revision++
      record.state.status = 'unsupported'; record.state.reason = 'external_harness'
      record.state.context = 'external'; record.state.actualHarness = 'external-cli'
      record.state.nextAction = 'native_session'
    } else if (record.state.status === 'unsupported') {
      // Returning from an external conversation cannot safely reuse its prefix.
      record.state.status = 'pending'; record.state.reason = 'new_session_required'
      record.state.pending = record.state.requested; record.state.nextAction = 'new_session'
    }
    if (!external && record.state.context === 'external') throw new Error('This Ink conversation contains external harness history. Use /clear for a native Guidance conversation.')
    if (!external && record.state.status === 'pending') select(record, record.state.requested)
    if (active.has(record.transcript)) throw new Error('An Ink Guidance turn is already active for this transcript')
    const requiresClear = !external && requireCurrentLeanPrefix(record)
    active.add(record.transcript)
    record.started = true
    const transcript = record.transcript
    return { state: { ...record.state }, scope: record.scope, requiresClear,
      end: async () => { active.delete(transcript); await releaseTurn() } }
  }) } catch (error) { active.delete(transcriptPath); await releaseTurn(); throw error }
}
/** /clear alone creates the new transcript. Capture before regenerating identity. */
export async function guidanceForClear() {
  return transact(async record => {
    if (active.has(record.transcript) || await check(`${record.transcript}.guidance-turn`, { realpath: false })) throw new Error('Wait for the active turn before /clear')
    return record.state.requested
  })
}
export async function inheritClearedGuidance(mode: GuidanceMode) {
  return transact(record => {
    if (record.started) throw new Error('Guidance handoff requires a fresh Ink conversation')
    select(record, mode)
  })
}

/** Explicit fork mapping supplied by the transcript loader, never a UUID→native cast.
 * Retain the scope/tool prefix along with history. The token is only accepted
 * inside the new session's own dispatcher; it is not an authorization grant.
 */
export async function forkInkGuidance(sourceTranscript: string, targetTranscript: string, targetID: string) {
  if (sourceTranscript === targetTranscript) throw new Error('Ink Guidance fork requires a different transcript')
  const sourcePath = `${sourceTranscript}.guidance.json`
  const release = await lock(sourcePath, { realpath: false, retries: { retries: 20, minTimeout: 10, maxTimeout: 100 } })
  try {
    let source: Record
    try { source = RecordSchema.parse(JSON.parse(await readFile(sourcePath, 'utf8'))) }
    catch (error) { if ((error as NodeJS.ErrnoException).code === 'ENOENT') return; throw error }
    if (source.transcript !== sourceTranscript) throw new Error('Ink Guidance fork source binding mismatch')
    const fork = { ...source, sessionID: targetID, transcript: targetTranscript, started: true,
      state: { ...source.state, revision: 0, context: source.state.context === 'external' ? 'external' : 'retained' } }
    await mkdir(dirname(targetTranscript), { recursive: true })
    await writeFile(`${targetTranscript}.guidance.json`, JSON.stringify(RecordSchema.parse(fork)), { flag: 'wx', mode: 0o600 })
  } finally { await release() }
}
