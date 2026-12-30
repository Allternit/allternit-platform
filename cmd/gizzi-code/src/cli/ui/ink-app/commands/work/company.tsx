import * as React from 'react'
import { Text } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command.js'
import { load, plainError, teamTitle, MAKE_ONE, safe, type Json } from '@/cli/work/company'
import { liveDeps } from '@/cli/work/company-live'
import { teamRows, teams as teamsText, type TeamRow } from '@/cli/work/company-own'
import { useLoaded, WorkPane } from './WorkPane'

type Shown = { name: string; made: boolean; note?: string; teams: TeamRow[] }
const STATE = { made: 'made', 'to be made': 'still to be made', off: 'off' } as const
const EMPTY = 'Your company has no teams yet. Add one: gizzi company add-team <name> --bot "Name: what it does"'

async function open(): Promise<Shown> {
  try {
    const got = await load(await liveDeps({ say: () => {} }))
    if (!got.kept) throw new Error(got.error ?? `There is no company here yet. ${MAKE_ONE}`)
    const company: Json = got.kept.company
    const { made, teams } = teamRows(company)
    return { name: safe(company.name) || 'Your company', made, note: got.note, teams }
  } catch (e) {
    throw new Error(plainError(e))
  }
}

/** The company from Office: your own and the built-in teams, their bots, and which bots are still to be made. */
export function CompanyPane({ onDone }: { onDone: () => void }): React.ReactNode {
  const { data, error, reload } = useLoaded<Shown>(open)
  return (
    <WorkPane
      title={data?.name ?? 'Company'}
      subtitle={data ? `${data.teams.length} ${data.teams.length === 1 ? 'team' : 'teams'}${data.made ? '' : ', planned'}` : undefined}
      header={data?.note ? <Text dimColor>{data.note}</Text> : undefined}
      items={data?.teams}
      error={error}
      empty={EMPTY}
      hint="↑/↓ move · r reload"
      onClose={onDone}
      onKey={input => { if (input === 'r') reload() }}
      renderRow={(t, sel) => (
        <Text bold={sel}>
          {safe(teamTitle(t.name, t.lead, t.bots.length))}
          {t.own ? <Text dimColor> · your own</Text> : null}
        </Text>
      )}
      detail={t => (
        <>
          {t.bots.map(b => (
            <Text key={b.key}>
              {'  '}{safe(b.name)}{b.lead ? ', leads' : ''} <Text dimColor>· {STATE[b.state]}</Text>
            </Text>
          ))}
          {t.rules.map(r => <Text key={r} dimColor>  - {safe(r)}</Text>)}
          <Text dimColor>
            {t.bots.some(b => b.state === 'to be made')
              ? `  Make its bots: gizzi company create${data?.made ? ` ${t.id}` : ''}`
              : `  More: gizzi company team ${t.id}`}
          </Text>
        </>
      )}
    />
  )
}

export const call: LocalJSXCommandCall = async (onDone, context) => {
  if (context.options?.isNonInteractiveSession) {
    try {
      onDone((await teamsText(await liveDeps({ say: () => {} }))).lines.join('\n'), { display: 'system' })
    } catch (e) {
      onDone(plainError(e), { display: 'system' })
    }
    return null
  }
  return <CompanyPane onDone={() => onDone(undefined, { display: 'skip' })} />
}
