import * as React from 'react'
import { Box, Text, useInput } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command'
import { listInbox, resolveInbox, snoozeInbox, type InboxItem } from '@/runtime/services/api/inbox'
import { dismissInbox, fetchReadyInbox, markReadySeen, type ReadyInbox } from '@/runtime/services/api/inbox-ready'
import { AnswerCardBox } from '../../components/AnswerCardBox'
import { shouldShowReady } from '../../components/answerCardModel'
import { openBrowser } from '../../utils/browser'
import type { AnswerAction } from '@/runtime/integrations/artifacts/answer-contract'

type State =
  | { kind: 'loading' }
  | { kind: 'error'; text: string }
  | { kind: 'ready'; items: InboxItem[]; cursor: number; notice?: string }

type DoneFn = (text: string, next?: { nextInput: string }) => void

/** Ready-for-you cards first, one at a time with number keys. Answering all of them, or `s`, posts the seen marker. */
function ReadyReview({ ready, onFinished, onDone }: { ready: ReadyInbox; onFinished: () => void; onDone: DoneFn }) {
  const cards = ready.items.filter(i => i.card)
  const [index, setIndex] = React.useState(0)
  const item = cards[index]
  const finish = React.useCallback(() => {
    void markReadySeen(ready.ready.newestSeq)
    onFinished()
  }, [ready, onFinished])
  const next = React.useCallback(() => (index + 1 >= cards.length ? finish() : setIndex(index + 1)), [index, cards.length, finish])
  useInput((input, key) => {
    if (key.escape || input === 'q') onDone('Inbox closed.')
    else if (input === 's') finish()
  })
  if (!item?.card) return null
  return (
    <Box flexDirection="column">
      <Text bold>Ready for you ({index + 1}/{cards.length})</Text>
      <AnswerCardBox
        key={item.id}
        card={item.card}
        onReply={text => onDone('Inbox closed.', { nextInput: text })}
        onMutation={async action => {
          await resolveInbox(item.id, 'approve')
          return `Allowed: ${action.label}`
        }}
        onInbox={async action => {
          if (action.role === 'dismiss') { await dismissInbox(item.id); return 'Dismissed.' }
          await snoozeInbox(item.id, new Date(Date.now() + 60 * 60_000).toISOString())
          return 'Snoozed for an hour.'
        }}
        onOpen={url => void openBrowser(url)}
        onSettled={() => setTimeout(next, 600)}
      />
      <Text dimColor>1-4 act · o open · s skip all · Esc close</Text>
    </Box>
  )
}

function InboxList({ onDone }: { onDone: (text: string) => void }) {
  const [state, setState] = React.useState<State>({ kind: 'loading' })
  const busy = React.useRef(false)

  const load = React.useCallback(async (notice?: string) => {
    try {
      const items = await listInbox('needs_you')
      setState(prev => ({ kind: 'ready', items, cursor: prev.kind === 'ready' ? Math.min(prev.cursor, Math.max(0, items.length - 1)) : 0, notice }))
    } catch (e) {
      setState({ kind: 'error', text: e instanceof Error ? e.message : String(e) })
    }
  }, [])
  React.useEffect(() => { void load() }, [load])

  useInput((input, key) => {
    if (key.escape || input === 'q') {
      onDone('Inbox closed.')
      return
    }
    if (state.kind === 'error') {
      if (input === 'r') { setState({ kind: 'loading' }); void load() }
      return
    }
    if (state.kind !== 'ready' || busy.current) return
    if (input === 'r') { void load(); return }
    if (key.upArrow || input === 'k') setState({ ...state, cursor: Math.max(0, state.cursor - 1), notice: undefined })
    else if (key.downArrow || input === 'j') setState({ ...state, cursor: Math.min(state.items.length - 1, state.cursor + 1), notice: undefined })
    else if (input === 'a' || input === 'd') {
      const item = state.items[state.cursor]
      if (!item) return
      const decision = input === 'a' ? 'approve' : 'deny'
      busy.current = true
      void resolveInbox(item.id, decision)
        .then(() => load(`${decision === 'approve' ? 'Approved' : 'Denied'}: ${item.action_summary}`))
        .catch(e => setState({ ...state, notice: e instanceof Error ? e.message : String(e) }))
        .finally(() => { busy.current = false })
    }
  })

  if (state.kind === 'loading') return <Text dimColor>Loading your inbox…</Text>
  if (state.kind === 'error') {
    return (
      <Box flexDirection="column">
        <Text color="error">Couldn't read the inbox: {state.text}</Text>
        <Text dimColor>r retry · Esc close</Text>
      </Box>
    )
  }
  return (
    <Box flexDirection="column">
      <Text bold>Needs you ({state.items.length})</Text>
      {state.items.length === 0 && <Text dimColor>Nothing needs you.</Text>}
      {state.items.map((i, n) => (
        <Box key={i.id} flexDirection="column" marginTop={1}>
          <Text bold={n === state.cursor}>{n === state.cursor ? '> ' : '  '}{i.action_summary}</Text>
          <Text dimColor>    {i.action_class} · {i.urgency} · due {i.deadline} · {i.id}</Text>
        </Box>
      ))}
      {state.notice && <Text color="warning">{state.notice}</Text>}
      <Box marginTop={1}>
        <Text dimColor>↑/↓ choose · a approve · d deny · r refresh · Esc close</Text>
      </Box>
    </Box>
  )
}

function InboxScreen({ onDone }: { onDone: DoneFn }) {
  const [ready, setReady] = React.useState<ReadyInbox | null | undefined>(undefined)
  const [skipped, setSkipped] = React.useState(false)
  React.useEffect(() => { void fetchReadyInbox().then(r => setReady(r)) }, [])
  if (ready === undefined) return <Text dimColor>Loading your inbox…</Text>
  if (!skipped && ready && shouldShowReady(ready.ready) && ready.items.some(i => i.card)) {
    return <ReadyReview ready={ready} onFinished={() => setSkipped(true)} onDone={onDone} />
  }
  return <InboxList onDone={onDone} />
}

/** /inbox — ready-for-you cards first, then the needs-you items; you approve or deny with a key. */
export const call: LocalJSXCommandCall = async (onDone, context) => {
  if (context.options?.isNonInteractiveSession) {
    onDone('Use `gizzi inbox` outside the TUI.', { display: 'system' })
    return null
  }
  return <InboxScreen onDone={(text, next) => onDone(text, { display: 'system', ...(next ? { nextInput: next.nextInput, submitNextInput: true } : {}) })} />
}
