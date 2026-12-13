import * as React from 'react'
import { Text } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { getActiveBotChat } from '../../bootstrap/state.js'
import { threadAccounts, useAccount } from '@/cli/commands/subs'
import { useLoaded, WorkPane } from './WorkPane'

function Picker({ id, close }: { id: string; close: () => void }) {
  const { data, error, reload } = useLoaded(() => threadAccounts(id))
  const [busy, setBusy] = React.useState(false)
  const [failure, setFailure] = React.useState<string>()
  return <WorkPane title="Subscriptions" subtitle={data?.tool} onClose={close}
    items={data?.accounts.filter(n => n !== data.current)}
    empty="No other signed-in account for this thread." error={failure ?? error}
    hint="Enter shares recent text and project access with the selected account · r refresh · esc close"
    renderRow={name => <Text>{data?.paused ? 'Continue with ' : 'Use '}{name}</Text>}
    notice={busy ? 'Switching…' : data?.current ? 'Current · ' + data.current : undefined}
    onKey={(key, name) => {
      if (busy) return
      if (key === 'r') { setFailure(undefined); reload(); return }
      if (!name || !data?.revision || key !== '\r') return
      setBusy(true)
      void useAccount(id, data.revision, name).then(close, () => {
        setBusy(false)
        setFailure('Could not switch. Press r to refresh.')
      })
    }} />
}

export const call: LocalJSXCommandCall = async (onDone, context, args) => {
  const id = args.trim() || getActiveBotChat()?.sessionId
  if (!id || context.options?.isNonInteractiveSession) {
    onDone('Use /subs SESSION_ID in an interactive Allternit chat, or subs in Terminal.', { display: 'system' })
    return null
  }
  return <Picker id={id} close={() => onDone(undefined, { display: 'skip' })} />
}
