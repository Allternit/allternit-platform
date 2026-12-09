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
import {
  addComputer,
  connectConnection,
  describeResult,
  formatHost,
  getPublicKey,
  parseHostOrThrow,
  type AddResult,
} from '@/cli/work/add-computer'
import { EmptyLine } from '../../components/EmptyLine'

/**
 * /computers: the Computers console in the terminal. Grouped list (Needs
 * attention first) with status and meters from the last sample; enter opens a
 * computer (o overview, s services, p ports); r refreshes. Read-only: an asleep
 * computer shows its last sample and is never woken. Waking, sleeping and
 * snapshots stay in `gizzi computers …`, which asks first. `a` adds a server
 * over SSH (same code as `gizzi computers add`).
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

type AddStage = 'host' | 'working' | 'password' | 'done'

/**
 * Add a computer: the same code as `gizzi computers add` (parse, save, connect).
 * Type user@host[:port], enter to connect. If the host refuses the sign-in you
 * can type its password once (shown as dots, never saved) to add your key, or
 * read the public key to place on the host yourself. Uses the only vault key;
 * with none or several, the message says to run the command with --key / --new-key.
 */
function AddPane({ onBack }: { onBack: () => void }): React.ReactNode {
  const [stage, setStage] = useState<AddStage>('host')
  const [text, setText] = useState('')
  const [lines, setLines] = useState<string[]>([])
  const [result, setResult] = useState<AddResult | undefined>()
  const [label, setLabel] = useState('')

  const finish = (r: AddResult, l: string) => {
    setResult(r)
    setLines(describeResult(r, l))
    setStage(r.state === 'auth_failed' ? 'password' : 'done')
    setText('')
  }
  const fail = (e: unknown) => {
    setLines([(e as Error).message])
    setStage('done')
  }
  const submit = () => {
    if (stage === 'host') {
      let parsed
      try {
        parsed = parseHostOrThrow(text)
      } catch (e) {
        return setLines([(e as Error).message])
      }
      const l = formatHost(parsed)
      setLabel(l)
      setLines([])
      setStage('working')
      addComputer(parsed, {})
        .then(r => finish(r, l))
        .catch(fail)
    } else if (stage === 'password' && result?.connectionId) {
      const password = text
      setText('')
      if (!password) return setStage('done')
      setStage('working')
      connectConnection(result.connectionId, result.keyId, password)
        .then(r => finish(r, label))
        .catch(fail)
    }
  }
  useInput((input, key) => {
    if (key.escape) return onBack()
    if (stage === 'working') return
    if (stage === 'done') {
      if (input === 'k' && result?.keyId) {
        getPublicKey(result.keyId)
          .then(pub => setLines(l => [...l, 'Add this public key to ~/.ssh/authorized_keys on the host:', pub]))
          .catch(fail)
      }
      return
    }
    if (key.return) return submit()
    if (key.backspace || key.delete) return setText(text.slice(0, -1))
    if (input && !key.ctrl && !key.meta) setText(text + input)
  })
  return (
    <Pane>
      <BlockTitle title="ADD A COMPUTER" />
      {stage === 'host' ? (
        <Box marginTop={1}>
          <Text>user@host[:port] </Text>
          <Text color="suggestion">{text}▌</Text>
        </Box>
      ) : null}
      {stage === 'working' ? <Text dimColor>Connecting to {label}…</Text> : null}
      {stage === 'password' ? (
        <Box marginTop={1}>
          <Text>One-time password (not saved, enter to skip) </Text>
          <Text color="suggestion">{'•'.repeat(text.length)}▌</Text>
        </Box>
      ) : null}
      {lines.map((l, i) => (
        <Text key={i} color={result?.state === 'connected' ? undefined : 'warning'}>{l}</Text>
      ))}
      <Box marginTop={1}>
        <Text dimColor>
          {stage === 'done' && result?.keyId && result.state === 'auth_failed' ? 'k show public key · ' : ''}
          {stage === 'done' ? 'esc back' : 'enter continue · esc cancel'}
        </Text>
      </Box>
    </Pane>
  )
}

export function ComputersPane({ onDone }: { onDone: () => void }): React.ReactNode {
  const { data, error, reload } = useLoaded(loadRows, 30_000)
  const [index, setIndex] = useState(0)
  const [open, setOpen] = useState<ConsoleRow | undefined>()
  const [showAgents, setShowAgents] = useState(false)
  const [adding, setAdding] = useState(false)
  const groups = React.useMemo(() => groupRows(data ?? []), [data])
  const rows = flatRows(groups)
  const at = Math.min(index, Math.max(0, rows.length - 1))
  useInput((input, key) => {
    if (open || showAgents || adding) return
    if (key.escape) return onDone()
    if (key.upArrow) return setIndex(Math.max(0, at - 1))
    if (key.downArrow) return setIndex(Math.min(rows.length - 1, at + 1))
    if (input === 'r') return reload()
    if (input === 'a') return setShowAgents(true)
    if (input === 'n') return setAdding(true)
    if (key.return && rows[at]) setOpen(rows[at])
  })
  if (showAgents) return <AgentsView onBack={() => setShowAgents(false)} />
  if (adding)
    return (
      <AddPane
        onBack={() => {
          setAdding(false)
          reload()
        }}
      />
    )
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
      {data && data.length === 0 ? <EmptyLine>No computers yet. Press n to add one over SSH, or link one with: gizzi computers link</EmptyLine> : null}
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
        <Text dimColor>↑/↓ choose · enter open · n add a computer · a agents · r refresh · esc close</Text>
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
