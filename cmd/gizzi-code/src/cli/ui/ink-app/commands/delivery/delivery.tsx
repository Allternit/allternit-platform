import * as React from 'react'
import { readFile } from 'node:fs/promises'
import path from 'node:path'
import { Box, Text, useInput } from '../../ink'
import type { LocalJSXCommandCall } from '../../types/command'
import {
  approveHold, callDeliveryTool, denyHold, formatDraft, formatLoad, formatToday, formatWeek, holdId, last4, listHolds, refreshMembership,
  DeliveryError, type Hold,
} from '@/cli/work/delivery'

const USAGE = 'Usage: /delivery today | load [truck] | week | add <photo path> | texts'
const MIME: Record<string, string> = { '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.png': 'image/png' }
const MAX_PHOTO = 8 * 1024 * 1024

/** One held text at a time: the exact words and the number's last 4. y approves, n denies, s skips, Esc closes. */
export function HoldCard({ holds, onDone }: { holds: Hold[]; onDone: (summary: string) => void }) {
  const [i, setI] = React.useState(0)
  const [log, setLog] = React.useState<string[]>([])
  const [busy, setBusy] = React.useState(false)
  const h = holds[i]
  const step = (line: string) => {
    const next = [...log, line]
    setLog(next)
    setBusy(false)
    if (i + 1 >= holds.length) onDone(next.join('\n'))
    else setI(i + 1)
  }
  useInput((input, key) => {
    if (busy) return
    if (key.escape) return onDone(log.concat(`${holds.length - i} left for the Delivery app.`).join('\n'))
    if (!h) return
    const who = `${h.order_no ?? h.order_id ?? holdId(h)}`
    if (input === 'y') {
      setBusy(true)
      approveHold(h).then(m => step(`${who}: ${m}`), e => step(`${who}: ${e instanceof Error ? e.message : String(e)}`))
    } else if (input === 'n') {
      setBusy(true)
      denyHold(h).then(m => step(`${who}: ${m}`), e => step(`${who}: ${e instanceof Error ? e.message : String(e)}`))
    } else if (input === 's') step(`${who}: skipped`)
  })
  if (!h) return null
  return (
    <Box flexDirection="column" borderStyle="round" paddingX={1}>
      <Text bold>Text {i + 1} of {holds.length}{h.kind ? ` · ${h.kind}` : ''}{h.order_no ? ` · order ${h.order_no}` : ''}</Text>
      <Text dimColor>To: number ending {last4(h)}</Text>
      <Box marginY={1}><Text>{h.body}</Text></Box>
      <Text dimColor>{busy ? 'Working…' : 'y approve and send · n deny · s skip · Esc close'}</Text>
    </Box>
  )
}

async function photoArg(raw: string) {
  const p = raw.trim().replace(/^["']|["']$/g, '')
  if (!p) throw new DeliveryError('Give the photo path: /delivery add <photo path>')
  const mime = MIME[path.extname(p).toLowerCase()]
  if (!mime) throw new DeliveryError('Photos must be .jpg or .png.')
  const data = await readFile(path.resolve(p)).catch(() => { throw new DeliveryError(`Can't read ${p}.`) })
  if (data.length > MAX_PHOTO) throw new DeliveryError('That photo is over 8 MB.')
  return { mime, data_base64: data.toString('base64') }
}

export const call: LocalJSXCommandCall = async (onDone, context, args) => {
  const [sub = '', ...rest] = (args ?? '').trim().split(/\s+/)
  const tail = rest.join(' ').trim()
  const say = (t: string) => { onDone(t, { display: 'system' }); return null }
  const interactive = !context.options?.isNonInteractiveSession
  try {
    let holds: Hold[] = []
    let text: string
    switch (sub) {
      case 'today': {
        const r = await callDeliveryTool('delivery_today')
        text = formatToday(r)
        holds = r?.pending_texts ?? []
        break
      }
      case 'week':
        text = formatWeek(await callDeliveryTool('delivery_week'))
        break
      case 'load': {
        const date = new Date().toISOString().slice(0, 10)
        text = formatLoad(await callDeliveryTool('delivery_truck_load', tail ? { truck_name: tail, date } : { date }))
        break
      }
      case 'add':
        text = formatDraft(await callDeliveryTool('delivery_add_order_from_photo', { photo: await photoArg(tail) }))
        break
      case 'texts':
        holds = await listHolds()
        text = holds.length ? `${holds.length} text${holds.length === 1 ? '' : 's'} waiting.` : 'No texts waiting.'
        break
      default:
        return say(USAGE)
    }
    void refreshMembership()
    if (holds.length === 0) return say(text)
    if (!interactive) return say(`${text}\nApprove this text in the Delivery app.`)
    return <HoldCard holds={holds} onDone={s => onDone(`${text}\n${s}`, { display: 'system' })} />
  } catch (e) {
    return say(e instanceof Error ? e.message : String(e))
  }
}
