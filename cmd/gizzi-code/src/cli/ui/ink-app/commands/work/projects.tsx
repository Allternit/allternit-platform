import * as React from 'react'
import { Text } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import {
  getProjectPad,
  listProjectSessions,
  attachProjectSession,
  detachProjectSession,
  listProjectThreads,
  approvalLines,
  approveThreadCurrent,
  delegateLines,
  getDelegateBoard,
  assignTaskLine,
  stepsLines,
  listCoordinatorMessages,
  sendCoordinatorBatch,
  decideProjectAction,
  getThreadEnvironment,
  setProjectVisibility,
  listOrgProjects,
  listRoutines,
  setRoutinePaused,
  errorCode,
  type CoordinatorMessage,
  type PrRef,
  listProjects,
  projectPadScope,
  PROJECT_STATE_LABELS,
  type Project,
  type ProjectPadResult,
  type ProjectState,
} from '@/cli/work/api'
import { useLoaded, WorkPane } from './WorkPane'

/**
 * /projects — the account's projects with the same status chips Desktop's
 * Projects shows (status page `state` + `next_action`, allternit-api
 * `/api/v1/cowork/projects`). Active first, then by last update.
 */
const CHIP_COLOR: Record<ProjectState, string> = {
  on_track: 'success',
  at_risk: 'warning',
  blocked: 'error',
  needs_decision: 'suggestion',
  done: 'inactive',
}

function chip(p: Project): { text: string; color?: string } {
  if (p.lifecycle === 'closed') return { text: 'Closed', color: 'inactive' }
  if (!p.state) return { text: 'No status' }
  return { text: PROJECT_STATE_LABELS[p.state], color: CHIP_COLOR[p.state] }
}

function hostOf(url?: string): string {
  try {
    return new URL(url ?? '').host
  } catch {
    return url ?? ''
  }
}

/** The pad as plain text lines: Notes (first 6 lines), Checklist, Links. */
export function padLines(r: ProjectPadResult): string[] {
  if (r.unsupported) return ['Update your computer to sync pads']
  if (!r.pad) return ['No pad yet']
  const d = r.pad.data ?? {}
  const out: string[] = []
  const notes = (d.notes ?? '').split('\n').map(l => l.trimEnd()).filter(l => l.trim())
  if (notes.length) out.push('Notes', ...notes.slice(0, 6).map(l => `  ${l}`), ...(notes.length > 6 ? ['  …'] : []))
  const items = d.checklist ?? []
  if (items.length) out.push('Checklist', ...items.map(i => `  [${i.done ? 'x' : ' '}] ${i.text ?? ''}`))
  const links = d.links ?? []
  if (links.length) out.push('Links', ...links.map(l => `  ${l.title || hostOf(l.url)} — ${hostOf(l.url)}`))
  return out.length ? out : ['No pad yet']
}

/** Pad text for the selected project. Latest threads are not in the data this view loads, so they are not shown. */
export function PadText({ result }: { result: ProjectPadResult }): React.ReactNode {
  return (
    <>
      {padLines(result).map((l, i) => (
        <Text key={i} dimColor={l.startsWith('  ') || l.startsWith('No pad') || l.startsWith('Update')} bold={/^[A-Z][a-z]+$/.test(l)}>
          {l}
        </Text>
      ))}
    </>
  )
}

function ProjectPadDetail({ project }: { project: Project }): React.ReactNode {
  // The list carries no project mode, so the scope uses "chat".
  const { data, error } = useLoaded(() => getProjectPad(projectPadScope(project.id)))
  if (error) return <Text dimColor>Couldn't load pad: {error}</Text>
  if (!data) return <Text dimColor>Loading pad…</Text>
  return (
    <>
      <ApprovalDetail project={project} />
      <PadText result={data} />
    </>
  )
}

function ApprovalDetail({ project }: { project: Project }): React.ReactNode {
  const { data } = useLoaded(async () => approvalLines(await listProjectThreads(project.id)))
  return (
    <>
      {(data ?? []).map((l, i) => (
        <Text key={i} color="suggestion">
          {l.replace('PROJECT', project.id)}
        </Text>
      ))}
    </>
  )
}

async function load(): Promise<Project[]> {
  const list = await listProjects()
  return list.sort(
    (a, b) =>
      Number(a.lifecycle === 'closed') - Number(b.lifecycle === 'closed') ||
      (b.updatedAt ?? '').localeCompare(a.updatedAt ?? ''),
  )
}


/** One coordinator message as plain readable lines. */
export function messageLines(m: CoordinatorMessage): string[] {
  const p = m.payload ?? {}
  const who = m.role === 'user' ? 'You' : 'Al'
  switch (m.kind) {
    case 'greeting':
      return [`${who}: ${m.text ?? 'Hello'}`, ...(p.starters ?? []).map((s: any) => `  - ${s.title}${s.hint ? ` (${s.hint})` : ''}`)]
    case 'working':
      return [`${who} is ${p.phase ?? 'working'}…${p.tasks?.length ? ` ${p.tasks.length} task(s)` : ''}`]
    case 'action':
      return [`Action ${p.actionId ?? m.id} · ${p.type ?? 'action'} · ${p.state ?? 'pending'}`, ...actionDetail(p)]
    case 'watch':
      return [`Watch run ${p.runId ?? ''} (routine ${p.routineId ?? ''})`]
    case 'fanout':
      return [`${who}: ${m.text ?? 'Started threads'}`, ...(p.tasks ?? []).map((t: any) => `  - ${t.title}${t.worker ? ` → ${t.worker}` : ''}${t.kept ? ' (kept)' : ''}${t.reopened ? ' (reopened)' : t.existing ? ' (follow-up)' : ''}`)]
    case 'routed': {
      const text = m.text ?? ''
      if (!p.reopened) return [`${who}: ${text}`]
      const title = p.threadTitle && !text.includes(p.threadTitle) ? ` · ${p.threadTitle}` : ''
      return [`${who}: ${text}${title} (reopened)`]
    }
    case 'synthesis':
      return [`${who}: ${m.text ?? ''}`, ...(p.threadRefs ?? []).map((t: any) => `  thread ${t.title} (${t.id}) · ${t.status}${prText(t.prs)}`)]
    default:
      return [`${who}: ${m.text ?? ''}`]
  }
}

function prText(prs?: PrRef[]): string {
  return prs?.length ? ` · ${prs.map(r => `${r.repo}#${r.number}`).join(', ')}` : ''
}

function actionDetail(p: any): string[] {
  if (p.merge?.prs) return p.merge.prs.map((r: any) => `  ${r.repo}#${r.number} ${r.title ?? ''} · ${r.state}`)
  if (p.watch) return [`  ${p.watch.name} · every ${p.watch.every}`]
  return []
}

const sleep = (ms: number) => new Promise(r => setTimeout(r, ms))

async function chatLines(project: string, text: string): Promise<string[]> {
  if (!text) {
    const msgs = (await listCoordinatorMessages(project)).slice(-20)
    return msgs.flatMap(messageLines).length ? msgs.flatMap(messageLines) : ['No messages yet.']
  }
  const sent = await sendCoordinatorBatch(project, text)
  const out = [`Sent (batch ${sent.batchId})`]
  let phase: string | undefined
  let msgs: CoordinatorMessage[] = []
  for (let i = 0; i < 60; i++) {
    await sleep(2000)
    msgs = await listCoordinatorMessages(project)
    const working = msgs.find(m => m.kind === 'working' && m.payload?.batchId === sent.batchId)
    if (!working) break
    if (working.payload?.phase !== phase) {
      phase = working.payload?.phase
      out.push(...messageLines(working))
    }
    if (i === 59) out.push('Still working. Run /projects chat ' + project + ' to see the reply.')
  }
  const after = sent.userMessage.createdAt
  for (const m of msgs) if (m.role !== 'user' && m.kind !== 'working' && m.createdAt > after) out.push(...messageLines(m))
  return out
}

async function actionsLines(project: string): Promise<string[]> {
  const latest = new Map<string, CoordinatorMessage>()
  for (const m of await listCoordinatorMessages(project)) if (m.kind === 'action' && m.payload?.actionId) latest.set(m.payload.actionId, m)
  const pending = [...latest.values()].filter(m => m.payload.state === 'pending')
  return pending.length
    ? pending.map(m => {
        const p = m.payload
        const prs = (p.merge?.prs ?? []).map((r: any) => `${r.repo}#${r.number}`).join(', ')
        return `${p.actionId} · ${p.type} · ${prs || p.watch?.name || '—'} · ${p.state}`
      })
    : ['No pending actions.']
}

async function prsLines(project: string): Promise<string[]> {
  const out: string[] = []
  for (const t of await listProjectThreads(project))
    for (const r of t.prs ?? []) out.push(`${r.repo}#${r.number} · ${r.state} · checks ${r.checks} · ${t.title}`)
  return out.length ? out : ['No pull requests linked to this project.']
}

async function decideLine(project: string, id: string, approve: boolean): Promise<string> {
  try {
    const r = await decideProjectAction(project, id, approve)
    return `${approve ? 'Approved' : 'Denied'} ${id} · ${r?.state ?? ''}`.trim()
  } catch (e) {
    if (errorCode(e) === 'person_required' || / failed: 403\b/.test(String((e as Error)?.message)))
      return 'Approve in the app: Gizzi cannot approve merges.'
    throw e
  }
}

async function watchLines(project: string, verb?: string, id?: string): Promise<string[]> {
  if (verb && id) {
    const r = await setRoutinePaused(id, verb === 'pause')
    return [`${verb === 'pause' ? 'Paused' : 'Resumed'} ${r.name ?? id}`]
  }
  const list = (await listRoutines()).filter(r => r.workspace_id === project)
  return list.length ? list.map(r => `${r.id} · ${r.status} · ${r.name}`) : ['No watches deliver to this project.']
}

async function envLines(thread: string): Promise<string[]> {
  const e = await getThreadEnvironment(thread)
  const out: string[] = []
  if (e.runsOn) out.push(`Runs on: ${e.runsOn.label ?? e.runsOn.kind}${e.runsOn.online === undefined ? '' : e.runsOn.online ? ' (online)' : ' (offline)'}`)
  const t = e.tools ?? {}
  if (t.skills?.length) out.push(`Skills: ${t.skills.map((s: any) => s.name).join(', ')}`)
  if (t.memory) out.push(`Memory: ${t.memory.scope}${t.memory.count === undefined ? '' : ` (${t.memory.count})`}`)
  if (t.connectors?.length) out.push(`Connectors: ${t.connectors.map((c: any) => `${c.name}${c.connected ? '' : ' (not connected)'}`).join(', ')}`)
  if (t.sandbox) out.push(`Sandbox: ${t.sandbox.mode}`)
  return out.length ? out : ['No environment details.']
}

async function orgLines(): Promise<string[]> {
  const r = await listOrgProjects()
  if (r.noOrg) return ['No organization']
  return r.projects.length ? r.projects.map(p => `${p.source} · ${p.ownerName ?? ''} · ${p.title}`) : ['No shared projects.']
}

async function shareLine(project: string, v: 'private' | 'org'): Promise<string> {
  try {
    const r = await setProjectVisibility(project, v)
    return r.listed === false ? 'Saved here; the cloud did not answer' : `Visibility ${r.visibility}`
  } catch (e) {
    const c = errorCode(e)
    if (c === 'no_org') return 'Join or create an organization to share'
    if (c === 'cloud_unreachable') return 'Saved here; the cloud did not answer'
    throw e
  }
}

export const call: LocalJSXCommandCall = async (onDone, context, args) => {
  const words = args.trim().split(/\s+/).filter(Boolean)
  if (words.length) {
    const [action, project, session, expected] = words
    try {
      let message: string
      if (action === 'sessions' && project && words.length === 2) {
        const sessions = await listProjectSessions(project)
        message = sessions.map(s => `${s.sessionId} · thread ${s.threadId} · ${s.originSurface ?? 'unknown origin'} · ${s.name ?? ''}`).join('\n') || 'No sessions in this project.'
      } else if (action === 'attach' && project && session && expected && words.length === 4) {
        const r = await attachProjectSession(project, session, expected === 'null' ? null : expected)
        message = `Attached ${r.sessionId} to ${r.projectId} · thread ${r.threadId}`
      } else if (action === 'detach' && project && session && words.length === 3) {
        const r = await detachProjectSession(project, session)
        message = `Detached ${r.sessionId} · thread ${r.threadId}`
      } else if (action === 'approve' && project && session && words.length === 3) {
        message = await approveThreadCurrent(project, session)
      } else if (action === 'delegate' && project && words.length === 2) {
        message = delegateLines(await getDelegateBoard(project)).join('\n')
      } else if (action === 'assign' && project && session && expected && words.length >= 4 && expected !== '--subagent') {
        message = await assignTaskLine(project, session, words.slice(3).join(' '))
      } else if (action === 'assign' && project && session && expected === '--subagent') {
        message = await assignTaskLine(project, session, null, words.slice(4).join(' ') || undefined)
      } else if (action === 'steps' && project && words.length === 2) {
        message = stepsLines(await listProjectThreads(project)).join('\n')
      } else if (action === 'chat' && project) {
        message = (await chatLines(project, words.slice(2).join(' '))).join('\n')
      } else if (action === 'prs' && project && words.length === 2) {
        message = (await prsLines(project)).join('\n')
      } else if (action === 'actions' && project && words.length === 2) {
        message = (await actionsLines(project)).join('\n')
      } else if ((action === 'approve-action' || action === 'deny-action') && project && session && words.length === 3) {
        message = await decideLine(project, session, action === 'approve-action')
      } else if (action === 'watch' && project && (words.length === 2 || ((session === 'pause' || session === 'resume') && expected && words.length === 4))) {
        message = (await watchLines(project, session, expected)).join('\n')
      } else if (action === 'env' && project && words.length === 2) {
        message = (await envLines(project)).join('\n')
      } else if (action === 'list' && project === '--org' && words.length === 2) {
        message = (await orgLines()).join('\n')
      } else if (action === 'share' && project && (session === 'private' || session === 'org') && words.length === 3) {
        message = await shareLine(project, session)
      } else {
        message = 'Usage: /projects | /projects delegate PROJECT | /projects assign PROJECT TASK WORKER|--subagent [NAME] | /projects steps PROJECT | /projects approve PROJECT THREAD | /projects sessions PROJECT | /projects attach PROJECT SESSION EXPECTED_PROJECT_OR_null | /projects detach PROJECT SESSION | /projects chat PROJECT [TEXT] | /projects prs PROJECT | /projects actions PROJECT | /projects approve-action PROJECT ID | /projects deny-action PROJECT ID | /projects watch PROJECT [pause|resume ROUTINE] | /projects env THREAD | /projects list --org | /projects share PROJECT private|org'
      }
      onDone(message, { display: 'system' })
    } catch (error) {
      onDone(`Project membership failed: ${error instanceof Error ? error.message : String(error)}. Refresh membership before retrying a conflict.`, { display: 'system' })
    }
    return null
  }
  if (context.options?.isNonInteractiveSession) {
    const list = await load().catch((e: Error) => e)
    onDone(
      list instanceof Error
        ? `Couldn't load projects: ${list.message}`
        : (
            await Promise.all(
              list.map(async p => {
                const pad = await getProjectPad(projectPadScope(p.id)).catch(() => undefined)
                const waiting = await listProjectThreads(p.id).then(approvalLines, () => [] as string[])
                const head = `[${chip(p).text}] ${p.title}${p.nextAction ? ` — next: ${p.nextAction}` : ''}`
                return [head, ...waiting.map(l => `  ${l.replace('PROJECT', p.id)}`), ...(pad ? padLines(pad).map(l => `  ${l}`) : [])].join('\n')
              }),
            )
          ).join('\n') || 'No projects yet.',
      { display: 'system' },
    )
    return null
  }
  function ProjectsPane() {
    const { data, error } = useLoaded(load)
    return (
      <WorkPane
        title="Projects"
        blockTitle
        subtitle={data ? `${data.filter(p => p.lifecycle === 'active').length} active` : undefined}
        items={data}
        error={error && `Couldn't load projects: ${error}`}
        empty="No projects yet. Create one in Allternit Desktop or with /cowork-project."
        hint="↑/↓ choose"
        onClose={() => onDone(undefined, { display: 'skip' })}
        renderRow={p => {
          const c = chip(p)
          return (
            <Text wrap="truncate-end">
              <Text color={c.color}>[{c.text}]</Text> {p.title}
              {p.kind ? <Text dimColor> · {p.kind}</Text> : null}
            </Text>
          )
        }}
        detail={p => (
          <>
            {p.nextAction ? <Text dimColor>Next: {p.nextAction}</Text> : null}
            <ProjectPadDetail key={p.id} project={p} />
          </>
        )}
      />
    )
  }
  return <ProjectsPane />
}
