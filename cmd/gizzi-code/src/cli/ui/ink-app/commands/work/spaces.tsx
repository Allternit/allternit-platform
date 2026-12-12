import React, { useState } from 'react'
import { Text } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { workspaceView, selectSpace } from '@/cli/spaces/client'
import { useLoaded, WorkPane } from './WorkPane'

export function SpacesPane({ onDone }: { onDone: () => void }) {
  const { data, error, reload } = useLoaded(workspaceView, 30_000)
  const [notice, setNotice] = useState<string>()
  return <WorkPane title="Workspaces · Beta" items={error ? undefined : data?.spaces} error={error} empty="No workspaces are available." hint="↑/↓ choose · enter select · esc close" onClose={onDone} notice={notice}
    renderRow={(space, selected) => <Text bold={selected}>{data?.selected === space.id ? '✓ ' : '  '}{space.name} · {space.kind}</Text>}
    detail={space => <>
      <Text dimColor>{space.members.length} members · {space.role}. Threads and files stay private.</Text>
      {space.id === data?.selected ? (data.items.length ? data.items.slice(0, 30).map(item => <Text key={`${item.type}:${item.id}`}>  {item.type} · {item.title}</Text>) : <Text dimColor>No placed items.</Text>) : <Text dimColor>Enter selects this workspace and loads its placed items.</Text>}
      <Text dimColor>Edit with gizzi spaces edit {space.id}.</Text>
    </>}
    onKey={(input, space) => { if (input === '\r' && space) void selectSpace(space.id).then(result => { setNotice(`Selected ${result.name}. Current session continues unchanged.`); reload() }).catch(e => setNotice(String(e.message ?? e))) }} />
}
export const call: LocalJSXCommandCall = async (onDone, context) => {
  if (context.options?.isNonInteractiveSession) {
    try { onDone(JSON.stringify(await workspaceView()), { display: 'system' }) }
    catch (e) { onDone(String((e as Error).message), { display: 'system' }) }
    return null
  }
  return <SpacesPane onDone={() => onDone(undefined, { display: 'skip' })} />
}
