import { randomUUID } from 'node:crypto'
import * as React from 'react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Box, Text, useInput } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { useTerminalSize } from '../../hooks/useTerminalSize'
import { getLiveSession } from '../../services/liveSession.js'
import { wrapAnsi } from '../../ink/wrapAnsi'
import { Pane } from '../../components/design-system/Pane'
import {
  decideApproval, FINAL_STATES, listTasks, readRun, reviewApproval, runsOf, shortId, startTask, stopRun, TasksError, waitingApprovals,
  type Approval, type ApprovalSummary, type TaskItem,
} from '@/runtime/services/api/automations'
import {
  approvalLink, approveBlocked, CANT_PROVE, needsYouLine, oneLine, outcomeLine, ANSWER_THERE, reviewBlocked, reviewLines, runLine,
  stateWord, stepLines, taskLine, waitForAnswer,
} from '@/runtime/services/api/automation-review'
import { approvalStates } from '@/cli/commands/automations'
import { openBrowser } from '../../utils/browser'
import { useLoaded, WorkPane } from '../work/WorkPane'

/** This session, when the engine knows it: a run's session can't start or stop anything. */
const caller = () => ({ sessionID: getLiveSession().sessionID })

const said = (e: unknown) => (e instanceof Error ? e.message : String(e))

type Row = { kind: 'ask'; approval: ApprovalSummary } | { kind: 'task'; task: TaskItem }

/** Everything one yes sends, a screen at a time. The keys that answer work once the last line was shown. */
export function TaskReview({ id, onClose }: { id: string; onClose: (notice?: string) => void }): React.ReactNode {
  const { columns, rows } = useTerminalSize()
  const [approval, setApproval] = useState<Approval>()
  const [failure, setFailure] = useState<string>()
  // Set when this terminal isn't the person: they answer in the browser, and this waits.
  const [link, setLink] = useState<string>()
  const [waited, setWaited] = useState<string>()
  const [top, setTop] = useState(0)
  const [read, setRead] = useState(false)
  const [note, setNote] = useState<string>()
  const busy = useRef(false)

  const open = useCallback(() => {
    setApproval(undefined)
    setTop(0)
    setRead(false)
    reviewApproval(id).then(setApproval, e => {
      if (e instanceof TasksError && e.code === 'forbidden_caller') setLink(approvalLink(id))
      else setFailure(said(e))
    })
  }, [id])
  useEffect(open, [open])
  useEffect(() => {
    if (!link) return
    const stop = new AbortController()
    void openBrowser(link)
    void waitForAnswer(id, approvalStates, { signal: stop.signal }).then(state => {
      if (!stop.signal.aborted) setWaited(outcomeLine(state))
    })
    return () => stop.abort()
  }, [id, link])

  const lines = useMemo(
    () => (approval ? reviewLines(approval).flatMap(l => wrapAnsi(l, Math.max(20, columns - 4), { hard: true, trim: false }).split('\n')) : []),
    [approval, columns],
  )
  const page = Math.max(5, rows - 10)
  const last = Math.max(0, lines.length - page)
  const at = Math.min(top, last)
  const blocked = approval ? reviewBlocked(approval) : null
  const noYes = approval && !blocked ? approveBlocked(approval) : null
  // A narrower window makes more lines: what was read before stays read, the text is the same.
  useEffect(() => {
    if (approval && at >= last) setRead(true)
  }, [approval, at, last])

  const answer = (decision: 'approve' | 'reject' | 'send_back', why?: string) => {
    if (!approval || busy.current) return
    busy.current = true
    decideApproval(approval, decision, why)
      .then(({ state }) => onClose(`${oneLine(approval.title)}: ${stateWord(state)}.`))
      .catch(e => {
        setFailure(said(e))
        if (e instanceof TasksError && e.code === 'approval_changed') open()
      })
      .finally(() => {
        busy.current = false
      })
  }

  useInput((input, key) => {
    if (note !== undefined) {
      if (key.escape) setNote(undefined)
      else if (key.return) {
        if (note.trim()) answer('send_back', note.trim())
      } else if (key.backspace || key.delete) setNote(n => n?.slice(0, -1))
      else if (input && !key.ctrl && !key.meta) setNote(n => (n ?? '') + input)
      return
    }
    if (key.escape || input === 'q') return onClose()
    if (key.upArrow) return setTop(Math.max(0, at - 1))
    if (key.downArrow) return setTop(Math.min(last, at + 1))
    if (input === ' ' || key.pageDown) return setTop(Math.min(last, at + page))
    if (key.pageUp) return setTop(Math.max(0, at - page))
    if (!approval || blocked || !read) return
    if (input === 'y' && !noYes) answer('approve')
    else if (input === 'n') answer('reject')
    else if (input === 'b' && approval.canSendBack) setNote('')
  })

  const hint = !approval || blocked ? 'esc close' : read ? `${noYes ? '' : 'y approve · '}n don't · ${approval.canSendBack ? 'b send back · ' : ''}↑/↓ read · esc close` : '↓ or space to read the rest before you answer · esc close'
  return (
    <Pane>
      {approval ? lines.slice(at, at + page).map((l, i) => <Text key={at + i}>{l || ' '}</Text>) : failure || link ? null : <Text dimColor>Loading…</Text>}
      {approval && last > 0 ? <Text dimColor>{`Lines ${at + 1} to ${Math.min(lines.length, at + page)} of ${lines.length}`}</Text> : null}
      {blocked ? <Text color="warning">{blocked}</Text> : null}
      {noYes ? <Text color="warning">{noYes}</Text> : null}
      {link ? (
        <>
          <Text>{CANT_PROVE}</Text>
          <Text>{link}</Text>
          <Text dimColor>{ANSWER_THERE}</Text>
          <Text color={waited ? undefined : 'warning'}>{waited ?? 'Waiting for your answer, up to 10 minutes…'}</Text>
        </>
      ) : null}
      {failure ? <Text color="warning">{failure}</Text> : null}
      {note !== undefined ? <Text>What should change? {note}▏</Text> : null}
      <Box marginTop={1}>
        <Text dimColor>{note !== undefined ? 'enter send back · esc cancel' : hint}</Text>
      </Box>
    </Pane>
  )
}

/** One run as it goes. */
function RunView({ id, onReview, onClose }: { id: string; onReview: (approval: string) => void; onClose: () => void }): React.ReactNode {
  const { data: run, error, reload } = useLoaded(() => readRun(id), 1_500)
  const [failure, setFailure] = useState<string>()
  const over = run ? FINAL_STATES.has(run.state) : false
  const approval = run && !over ? run.needsYou?.approvalId : undefined
  useInput((input, key) => {
    if (key.escape || input === 'q') onClose()
    else if (input === 's' && run && !over) stopRun(run.id, caller()).then(reload, e => setFailure(said(e)))
    else if (key.return && approval) onReview(approval)
  })
  const waits = run ? needsYouLine(run) : null
  return (
    <Pane>
      {run ? <Text bold>{runLine(run)}</Text> : error ? null : <Text dimColor>Loading…</Text>}
      {run ? stepLines(run).map((l, i) => <Text key={i}>{l}</Text>) : null}
      {waits ? <Text color="warning">{approval ? oneLine(run?.needsYou?.message) : waits}</Text> : null}
      {error || failure ? <Text color="warning">{failure ?? error}</Text> : null}
      <Box marginTop={1}>
        <Text dimColor>{`${approval ? 'enter review · ' : ''}${run && !over ? 's stop · ' : ''}esc back`}</Text>
      </Box>
    </Pane>
  )
}

function AutomationsPane({ onDone }: { onDone: () => void }): React.ReactNode {
  const { data, error, reload } = useLoaded(async (): Promise<Row[]> => {
    const [tasks, waiting] = await Promise.all([listTasks(), waitingApprovals()])
    return [...waiting.map(approval => ({ kind: 'ask' as const, approval })), ...tasks.map(task => ({ kind: 'task' as const, task }))]
  }, 10_000)
  const [notice, setNotice] = useState<string>()
  const [failure, setFailure] = useState<string>()
  const [open, setOpen] = useState<{ run: string } | { review: string }>()

  if (open && 'review' in open) {
    return (
      <TaskReview
        id={open.review}
        onClose={text => {
          setNotice(text)
          setOpen(undefined)
          reload()
        }}
      />
    )
  }
  if (open && 'run' in open) return <RunView id={open.run} onReview={review => setOpen({ review })} onClose={() => { setOpen(undefined); reload() }} />

  const start = (task: TaskItem, test: boolean) => {
    if (task.source !== 'flow') return setFailure('This one was made another way. Open it in the Allternit app.')
    startTask(shortId(task), { key: randomUUID(), test }, caller()).then(run => setOpen({ run: run.id }), e => setFailure(said(e)))
  }
  const latest = async (task: TaskItem) => {
    const id = task.source === 'flow' ? (task.lastRun?.id ?? (await runsOf(shortId(task)))[0]?.id) : undefined
    if (id) setOpen({ run: id })
    else setFailure('No runs to show here yet.')
  }
  return (
    <WorkPane
      title="Automation Tasks"
      items={data}
      error={failure ?? error}
      notice={notice}
      empty="No tasks yet. Make one in the Allternit app."
      hint="↑/↓ choose · enter open · r run · t test run"
      onClose={onDone}
      onKey={(input, row) => {
        if (!row) return
        setFailure(undefined)
        setNotice(undefined)
        if (row.kind === 'ask') {
          if (input === '\r') setOpen({ review: row.approval.id })
        } else if (input === '\r') latest(row.task).catch(e => setFailure(said(e)))
        else if (input === 'r' || input === 't') start(row.task, input === 't')
      }}
      renderRow={row =>
        row.kind === 'ask' ? (
          <Text wrap="truncate-end" color="warning">
            Waits for your yes: {oneLine(row.approval.title)} · {oneLine(row.approval.automationName)}
          </Text>
        ) : (
          <Text wrap="truncate-end">
            {oneLine(row.task.name)}
            <Text dimColor>{` · ${oneLine(row.task.summary)} · ${stateWord(row.task.status)}`}</Text>
          </Text>
        )
      }
    />
  )
}

export const call: LocalJSXCommandCall = async (onDone, context) => {
  if (context.options?.isNonInteractiveSession) {
    const list = await listTasks().catch((e: Error) => e)
    onDone(list instanceof Error ? list.message : list.map(taskLine).join('\n') || 'No tasks yet.', { display: 'system' })
    return null
  }
  return <AutomationsPane onDone={() => onDone(undefined, { display: 'skip' })} />
}
