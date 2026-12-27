import * as React from 'react'
import { Text } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { getActiveBotChat } from '../../bootstrap/state.js'
import { accountName, blockedText, SHARE_NOTE, threadAccounts, usageText, useAccount } from '@/cli/commands/accounts'
import { useLoaded, WorkPane } from './WorkPane'

function Picker({ id, close }: { id: string; close: () => void }) {
  const { data, error, reload } = useLoaded(() => threadAccounts(id))
  const [busy, setBusy] = React.useState(false)
  const [failure, setFailure] = React.useState<string>()
  const blocked = data && blockedText(data)
  return <WorkPane title="Accounts" subtitle={data?.tool} onClose={close}
    items={data && (data.kind === 'none' ? [] : data.accounts)}
    empty="This thread has no accounts to choose from." error={failure ?? error}
    header={blocked ? <Text dimColor>{blocked}</Text> : undefined}
    hint={data?.can_switch && !blocked ? 'Enter switches this thread · ' + SHARE_NOTE + ' · r refresh' : 'r refresh'}
    renderRow={a => <Text>{a.id === data?.current ? '✓ ' : '  '}{accountName(a)}{a.plan ? ' · ' + a.plan : ''} <Text dimColor>{data?.legacy ? '' : usageText(a)}</Text></Text>}
    notice={busy ? 'Switching…' : undefined}
    onKey={(key, account) => {
      if (busy) return
      if (key === 'r') { setFailure(undefined); reload(); return }
      if (!account || !data || key !== '\r' || account.id === data.current) return
      if (account.authenticated === false) { setFailure('Needs sign-in'); return }
      setBusy(true)
      void useAccount(id, data, account.id).then(close, (e: unknown) => {
        setBusy(false)
        setFailure(e instanceof Error ? e.message : String(e))
        // A refused switch means the view is stale; reload, and leave the choice to the person.
        reload()
      })
    }} />
}

export const call: LocalJSXCommandCall = async (onDone, context, args) => {
  const id = args.trim() || getActiveBotChat()?.sessionId
  if (!id || context.options?.isNonInteractiveSession) {
    onDone('Use /accounts SESSION_ID in an interactive Allternit chat, or `gizzi accounts` in Terminal.', { display: 'system' })
    return null
  }
  return <Picker id={id} close={() => onDone(undefined, { display: 'skip' })} />
}
