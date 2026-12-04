import * as React from 'react'
import { useEffect, useState } from 'react'
import { Pane } from '../../components/design-system/Pane'
import { BlockTitle } from '../../components/BlockTitle'
import { Box, Text, useInput } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { bytes, formatPorts, formatServices, uptime, type ConsoleRow } from '@/cli/work/console'
import { loadAgents, loadDetail, loadRows } from '@/cli/work/console-read'
import { agentLine, applyAgentEvent, followAgentEvents, resumeBreaker, stopAgent, stopAll, type AgentsReply, type ComputerAgent } from '@/runtime/tools/computer-toolset/agents-client'
import { attentionReasons, ATTENTION_GROUP, flatRows, groupRows, isAsleep, meterLine } from '@/cli/work/console-view'
import { useLoaded } from './WorkPane'
import { EmptyLine } from '../../components/EmptyLine'

/**
 * /computers: the Computers console in the terminal. Grouped list (Needs
 * attention first) with status and meters from the last sample; enter opens a
 * computer (o overview, s services, p ports); r refreshes. Read-only: an asleep
 * computer shows its last sample and is never woken. Waking, sleeping and
 * snapshots stay in `gizzi computers …`, which asks first.
 */
type Tab = 'overview' | 'services' | 'ports'

function Detail({ row, onBack }: { row: ConsoleRow; onBack: () => void }): React.ReactNode {
  const { data, error, reload } = useLoaded(() => loadDetail(row))
  const [tab, setTab] = useState<Tab>('overview')
  useInput((input, key) => {
    if (key.escape) return onBack()
    if (input === 'r') return reload()
    if (input === 'o') setTab('overview')
    if (input === 's') setTab('services')
    if (input === 'p') setTab('ports')
  })
  const snap = data?.snapshot
  return (
    <Pane>
      <Box>
        <Text bold>{row.name}</Text>
        <Text dimColor> · {data?.asleep ? 'asleep, last sample' : (row.status ?? 'unknown')}</Text>
      </Box>
      {error ? <Text color="warning">{error}</Text> : null}
      {!data && !error ? <Text dimColor>Loading…</Text> : null}
      {data && tab === 'overview' ? (
        <Box flexDirection="column">
          {snap ? (
            <>
              <Text>{snap.os.name} {snap.os.version} ({snap.os.arch}) · up {uptime(snap.uptimeSec)}</Text>
              <Text>{meterLine(snap)}</Text>
              <Text>Memory {bytes(snap.memory.usedBytes)} of {bytes(snap.memory.totalBytes)}</Text>
              {snap.disk.map(d => (
                <Text key={d.mount}>Disk {d.mount} {bytes(d.usedBytes)} of {bytes(d.totalBytes)}</Text>
              ))}
              <Text dimColor>Sampled {snap.sampledAt}</Text>
            </>
          ) : (
            <Text dimColor>No health sample yet.</Text>
          )}
          {attentionReasons(row).map(r => (
            <Text key={r} color="warning">⚠ {r}</Text>
          ))}
          {data.asleep ? <Text dimColor>Asleep. Wake it with: gizzi computers wake "{row.name}"</Text> : null}
        </Box>
      ) : null}
      {data && tab === 'services' ? <Text>{data.asleep ? 'Asleep: services are not available until it wakes.' : formatServices(data.services.slice(0, 20))}</Text> : null}
      {data && tab === 'ports' ? <Text>{data.asleep ? 'Asleep: ports are not available until it wakes.' : formatPorts(data.ports.slice(0, 20))}</Text> : null}
      <Box marginTop={1}>
        <Text dimColor>o overview · s services · p ports · r refresh · esc back</Text>
      </Box>
    </Pane>
  )
}

const STOPPABLE = new Set(['working', 'needs_you', 'paused'])

/**
 * Agents list: who is driving which computer. Live from the event stream,
 * polling every 5 s when the stream is down. x stops the selected run, X stops
 * all at once (no question: it is the panic key), r resumes a paused breaker.
 */
function AgentsView({ onBack }: { onBack: () => void }): React.ReactNode {
  const [reply, setReply] = useState<AgentsReply | undefined>()
  const [agents, setAgents] = useState<ComputerAgent[]>([])
  const [error, setError] = useState<string | undefined>()
  const [note, setNote] = useState<string | undefined>()
  const [index, setIndex] = useState(0)
  const [tick, setTick] = useState(0)
  useEffect(() => {
    let stopped = false
    const ctl = new AbortController()
    let timer: ReturnType<typeof setTimeout> | undefined
    const poll = async () => {
      try {
        const r = await loadAgents('active')
        if (stopped) return
        setReply(r)
        setAgents(r.agents)
        setError(undefined)
      } catch (e) {
        if (!stopped) setError(e instanceof Error ? e.message : String(e))
      } finally {
        if (!stopped) timer = setTimeout(poll, 5_000)
      }
    }
    void poll()
    // Live updates; the poll above keeps running as the fallback and the resync.
    void followAgentEvents(e => {
      if (e.type === 'breaker.changed' && e.data?.breaker) setReply(r => (r ? { ...r, breaker: e.data.breaker } : r))
      else setAgents(a => applyAgentEvent(a, e))
    }, ctl.signal).catch(() => {})
    return () => {
      stopped = true
      ctl.abort()
      if (timer) clearTimeout(timer)
    }
  }, [tick])
  const at = Math.min(index, Math.max(0, agents.length - 1))
  const breaker = reply?.breaker
  const act = (fn: () => Promise<string>) =>
    fn().then(setNote, (e: Error) => setNote(e.message)).finally(() => setTick(t => t + 1))
  useInput((input, key) => {
    if (key.escape) return onBack()
    if (key.upArrow) return setIndex(Math.max(0, at - 1))
    if (key.downArrow) return setIndex(Math.min(agents.length - 1, at + 1))
    const sel = agents[at]
    if (input === 'x' && sel && STOPPABLE.has(sel.status)) void act(async () => { await stopAgent(sel.run_id); return 'Stopped 1 agent' })
    if (input === 'X') void act(async () => { const r = await stopAll(); return `Stopped ${r.stopped} agent${r.stopped === 1 ? '' : 's'}` })
    if (input === 'r') {
      if (breaker && breaker.state !== 'closed') void act(async () => { await resumeBreaker(); return 'Resumed' })
      else setTick(t => t + 1)
    }
  })
  return (
    <Pane>
      <Box>
        <BlockTitle title="AGENTS" />
        {reply ? <Text dimColor> · {reply.counts.active} active</Text> : null}
      </Box>
      {breaker && breaker.state !== 'closed' ? <Text color="warning">Paused · {breaker.reason ?? breaker.state} · r to resume</Text> : null}
      {error ? <Text color="warning">{error}</Text> : null}
      {note ? <Text>{note}</Text> : null}
      {!reply && !error ? <Text dimColor>Loading…</Text> : null}
      {reply && agents.length === 0 ? <EmptyLine>No agents are driving your computers.</EmptyLine> : null}
      {agents.map((a, n) => (
        <Box key={a.run_id}>
          <Text color={n === at ? 'suggestion' : undefined}>{n === at ? '❯ ' : '  '}</Text>
          <Text wrap="truncate-end" color={a.status === 'needs_you' ? 'warning' : undefined}>{agentLine(a)}</Text>
        </Box>
      ))}
      <Box marginTop={1}>
        <Text dimColor>↑/↓ choose · x stop · X stop all · r {breaker && breaker.state !== 'closed' ? 'resume' : 'refresh'} · esc back</Text>
      </Box>
    </Pane>
  )
}

export function ComputersPane({ onDone }: { onDone: () => void }): React.ReactNode {
  const { data, error, reload } = useLoaded(loadRows, 30_000)
  const [index, setIndex] = useState(0)
  const [open, setOpen] = useState<ConsoleRow | undefined>()
  const [showAgents, setShowAgents] = useState(false)
  const groups = React.useMemo(() => groupRows(data ?? []), [data])
  const rows = flatRows(groups)
  const at = Math.min(index, Math.max(0, rows.length - 1))
  useInput((input, key) => {
    if (open || showAgents) return
    if (key.escape) return onDone()
    if (key.upArrow) return setIndex(Math.max(0, at - 1))
    if (key.downArrow) return setIndex(Math.min(rows.length - 1, at + 1))
    if (input === 'r') return reload()
    if (input === 'a') return setShowAgents(true)
    if (key.return && rows[at]) setOpen(rows[at])
  })
  if (showAgents) return <AgentsView onBack={() => setShowAgents(false)} />
  if (open) return <Detail row={open} onBack={() => setOpen(undefined)} />
  let n = -1
  return (
    <Pane>
      <Box>
        <BlockTitle title="COMPUTERS" />
        {data ? <Text dimColor> · {data.length}</Text> : null}
      </Box>
      {error ? <Text color="warning">{error}</Text> : null}
      {!data && !error ? <Text dimColor>Loading…</Text> : null}
      {data && data.length === 0 ? <EmptyLine>No computers yet. Link one with: gizzi computers link</EmptyLine> : null}
      {groups.map(g => (
        <Box key={g.name} flexDirection="column" marginTop={1}>
          <Text bold color={g.name === ATTENTION_GROUP ? 'warning' : undefined}>{g.name}</Text>
          {g.rows.map(r => {
            n += 1
            const selected = n === at
            return (
              <Box key={r.id}>
                <Text color={selected ? 'suggestion' : undefined}>{selected ? '❯ ' : '  '}</Text>
                <Text wrap="truncate-end">
                  {r.name}
                  <Text dimColor> · {isAsleep(r) ? 'asleep · last sample' : (r.status ?? 'unknown')} · {meterLine(r.lastSample)}</Text>
                </Text>
              </Box>
            )
          })}
        </Box>
      ))}
      <Box marginTop={1}>
        <Text dimColor>↑/↓ choose · enter open · a agents · r refresh · esc close</Text>
      </Box>
    </Pane>
  )
}

export const call: LocalJSXCommandCall = async (onDone, context) => {
  if (context.options?.isNonInteractiveSession) {
    const list = await loadRows().catch((e: Error) => e)
    onDone(
      list instanceof Error
        ? list.message
        : groupRows(list)
            .map(g => `${g.name}\n${g.rows.map(r => `  ${r.name} · ${isAsleep(r) ? 'asleep' : (r.status ?? 'unknown')} · ${meterLine(r.lastSample)}`).join('\n')}`)
            .join('\n') || 'No computers yet.',
      { display: 'system' },
    )
    return null
  }
  return <ComputersPane onDone={() => onDone(undefined, { display: 'skip' })} />
}
