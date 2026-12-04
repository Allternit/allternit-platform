import chalk from '@/shared/util/chalk'
import * as React from 'react'
import { useEffect, useState } from 'react'
import { RuntimeLocked, RuntimePicker, type RuntimePick } from '../../components/RuntimePicker'
import { COMMON_HELP_ARGS } from '../../constants/xml'
import { getActiveBotChat, setActiveBotChat } from '../../bootstrap/state'
import { Select } from '../../components/CustomSelect/select'
import { Text } from '../../ink'
import instances from '../../ink/instances.js'
import { getSessionId } from '../../bootstrap/state'
import {
  fetchRuntimeCard,
  formatRuntimeCard,
  agoLabel,
  listRuntimeSessions,
  runtimeOpenArgv,
  startRuntimeSession,
  stopRuntimeSession,
  type RuntimeSessionRecord,
  type RuntimeTerminal,
} from '../../services/mcp/appView'
import { spawnSync } from 'child_process'
import { useAppState, useSetAppState } from '../../state/AppState'
import { persistModelPick } from '../../state/onChangeAppState'
import type { LocalJSXCommandCall, LocalJSXCommandOnDone } from '../../types/command'
import { getDefaultMainLoopModel } from '../../utils/model/model'
import { getBot, type Bot } from '@/runtime/bots/bot-store'
import { listRuntimes, resolveRuntime, type BotBrainLike, type RuntimeEntry } from '@/runtime/providers/discovery/runtime-registry'

// The record rules live in `gizzi agents bot edit --runtime/--brain`; loaded
// lazily so the TUI's command table does not pull the bot CLI in at start.
const botCli = () => import('@/cli/commands/bot')

/** provider/model, or null for an alias or no pick (the auto-switch needs a provider). */
function asRef(model: string | null | undefined): string | null {
  return model && model.indexOf('/') > 0 ? model : null
}

/** The runtime a plain session runs on: the CLI its brain belongs to, else Allternit. */
function sessionRuntime(model: string | null): string {
  const provider = model?.split('/')[0]
  return listRuntimes().find(r => r.tool && r.tool === provider)?.id ?? 'allternit'
}

type BotState =
  | { status: 'none' }
  | { status: 'loading' }
  | { status: 'error'; message: string }
  | { status: 'connected'; bot: Bot; vendor: string }
  | { status: 'ready'; bot: Bot }

function RuntimeCommand({ onDone, focusRuntime }: { onDone: LocalJSXCommandOnDone; focusRuntime?: string }) {
  const chat = getActiveBotChat()
  const mainLoopModel = useAppState(s => s.mainLoopModel)
  const setAppState = useSetAppState()
  const [state, setState] = useState<BotState>(chat ? { status: 'loading' } : { status: 'none' })

  useEffect(() => {
    if (!chat) return
    let cancelled = false
    void (async () => {
      const bot = await getBot(chat.botName)
      if (!bot) return setState({ status: 'error', message: `bot '${chat.botName}' not found` })
      const { connectedVendor } = await botCli()
      const vendor = await connectedVendor(bot)
      if (cancelled) return
      setState(vendor ? { status: 'connected', bot, vendor } : { status: 'ready', bot })
    })().catch(e => {
      if (!cancelled) setState({ status: 'error', message: (e as Error).message })
    })
    return () => {
      cancelled = true
    }
  }, [])

  useEffect(() => {
    if (state.status === 'error') onDone(`Could not open /runtime: ${state.message}`, { display: 'system' })
  }, [state])

  const [helpers, setHelpers] = useState<Awaited<ReturnType<typeof botCli>>>()
  useEffect(() => {
    void botCli().then(setHelpers).catch(e => onDone(`Could not open /runtime: ${(e as Error).message}`, { display: 'system' }))
  }, [])

  if (state.status === 'loading' || !helpers) return <Text dimColor={true}>Loading runtimes…</Text>
  if (state.status === 'error') return null
  if (state.status === 'connected') {
    return <RuntimeLocked botName={state.bot.name} vendor={state.vendor} onDone={() => onDone(`${state.bot.name} is run by ${state.vendor}.`, { display: 'system' })} />
  }

  const bot = state.status === 'ready' ? state.bot : null
  const currentBrain = bot ? asRef(bot.model ?? bot.botBrain?.modelRef) : asRef(mainLoopModel) ?? asRef(getDefaultMainLoopModel())
  const currentRuntime = bot ? resolveRuntime((bot.botBrain ?? {}) as BotBrainLike).runtime : sessionRuntime(currentBrain)

  // Same auto-switch rule as `bot edit --runtime`: keep a brain that fits,
  // else the runtime CLI's default model, with the one-line note.
  const planRuntime = (r: RuntimeEntry) => {
    const change = helpers.applyRuntimeBrain({ prev: bot?.botBrain ?? null, currentModel: currentBrain, runtime: r.id })
    return { brain: change.model !== undefined ? change.model : currentBrain, note: change.note }
  }

  const handleSelect = async ({ runtime, brain, note }: RuntimePick) => {
    const suffix = note ? `\n${note}` : ''
    if (bot) {
      try {
        // The record write `gizzi agents bot edit --runtime --brain` does.
        const change = helpers.applyRuntimeBrain({ prev: bot.botBrain, currentModel: bot.model, runtime: runtime.id, brain })
        const { updateBot } = await import('@/runtime/bots/bot-store')
        const saved = await updateBot(bot.name, { model: change.model, botBrain: change.botBrain })
        const live = getActiveBotChat()
        if (live && live.botName === chat?.botName) setActiveBotChat({ ...live, model: saved.model ?? null })
        onDone(`${saved.name} now works with ${chalk.bold(runtime.name)} and thinks with ${chalk.bold(saved.model ?? brain)}.${change.note && change.note !== note ? `\n${change.note}` : suffix}`)
      } catch (e) {
        onDone(`Could not save: ${(e as Error).message}`, { display: 'system' })
      }
      return
    }
    // A plain session: the brain is set the way /model sets it. The session
    // has no runtime field of its own; the runtime is the brain's CLI.
    if (brain === mainLoopModel) persistModelPick(brain)
    setAppState(prev => ({ ...prev, mainLoopModel: brain, mainLoopModelForSession: null }))
    onDone(`Runtime ${chalk.bold(runtime.name)} · brain ${chalk.bold(brain)}${suffix}`)
  }

  return (
    <RuntimePicker
      initialRuntime={currentRuntime}
      focusRuntime={focusRuntime}
      initialBrain={currentBrain}
      subject={bot?.title || bot?.name || 'This session'}
      planRuntime={planRuntime}
      onSelect={pick => void handleSelect(pick)}
      onCancel={() => onDone('Kept the runtime and brain', { display: 'system' })}
    />
  )
}

/**
 * `/runtime open <id>` (plan D5): tether to the runtime's card session, hand
 * the terminal to the real CLI with inherited stdio (resuming the vendor
 * session when there is one), and take the terminal back when it exits.
 */
function OpenRuntime({ runtimeId, resumeSession, onDone }: { runtimeId: string; resumeSession?: RuntimeSessionRecord; onDone: LocalJSXCommandOnDone }) {
  useEffect(() => {
    void (async () => {
      const { getRuntime } = await import('@/runtime/providers/discovery/runtime-registry')
      const r = getRuntime(runtimeId)
      if (!r) return onDone(`Unknown runtime '${runtimeId}'. See gizzi runtime catalog --all.`, { display: 'system' })
      // The same session as the card: start it, or bring back this chat's.
      const session = resumeSession ?? (await startRuntimeSession({ runtimeId: r.id, hostSessionId: String(getSessionId()), cwd: process.cwd() }))
      const terminal = (r as { terminal?: RuntimeTerminal }).terminal
      const plan = runtimeOpenArgv(terminal, r.tool, session?.vendorSessionId)
      if (!plan) return onDone(`${r.name} has no terminal command. Use /runtime to pick it as the brain's runtime instead.`, { display: 'system' })
      if (session?.state === 'connect') return onDone(`${r.name}: ${session.connect?.message ?? 'not connected on this computer.'}`, { display: 'system' })

      const ink = instances.get(process.stdout)
      ink?.enterAlternateScreen()
      let status: number | null = null
      let spawnError: string | undefined
      try {
        const res = spawnSync(plan.argv[0]!, plan.argv.slice(1), { stdio: 'inherit', cwd: process.cwd() })
        status = res.status
        if (res.error) spawnError = res.error.message
      } finally {
        ink?.exitAlternateScreen()
      }
      if (spawnError) return onDone(`Could not start ${plan.argv[0]}: ${spawnError}`, { display: 'system' })

      const note = session
        ? plan.fresh && session.vendorSessionId == null && terminal?.resume === null
          ? 'Started a new session. This tool cannot resume the old one.'
          : ''
        : 'Not tethered: the Allternit API was not reachable, so this card was not updated.'
      const card = session ? await fetchRuntimeCard(session.id) : undefined
      const text = card ? formatRuntimeCard(card.session, card.items) : `${r.name} closed (exit ${status ?? '?'}).`
      onDone([text, note].filter(Boolean).join('\n'), { display: 'system' })
    })().catch(e => onDone(`Could not open the runtime: ${(e as Error).message}`, { display: 'system' }))
  }, [])
  return <Text dimColor={true}>Opening {runtimeId}…</Text>
}

/** `/runtime sessions`: runtime session cards to pick up; picking one runs open with resume. */
function RuntimeSessions({ onDone }: { onDone: LocalJSXCommandOnDone }) {
  const [sessions, setSessions] = useState<RuntimeSessionRecord[] | null>(null)
  const [picked, setPicked] = useState<RuntimeSessionRecord>()
  useEffect(() => {
    void listRuntimeSessions().then(setSessions)
  }, [])
  useEffect(() => {
    if (sessions && sessions.length === 0) onDone('No runtime sessions yet. /runtime open <id> starts one (for example /runtime open claude).', { display: 'system' })
  }, [sessions])
  if (picked) return <OpenRuntime runtimeId={picked.runtimeId} resumeSession={picked} onDone={onDone} />
  if (!sessions) return <Text dimColor={true}>Loading runtime sessions…</Text>
  if (sessions.length === 0) return null
  return (
    <Select
      options={sessions.map(s => ({
        label: `${s.name} · ${s.state}${s.lastActiveAt ? ` · ${agoLabel(s.lastActiveAt)}` : ''}`,
        description: s.resumable === false ? 'starts a new session (cannot resume)' : 'pick up where you left off',
        value: s.id,
      }))}
      onChange={(id: string) => setPicked(sessions.find(s => s.id === id))}
      onCancel={() => onDone('No session picked', { display: 'system' })}
    />
  )
}

export const call: LocalJSXCommandCall = async (onDone, _context, args) => {
  args = args?.trim() || ''
  if (COMMON_HELP_ARGS.includes(args)) {
    onDone('Run /runtime to choose the runtime (how it works), then the brain (how it thinks). /runtime <id> starts on that runtime. /runtime open <id> hands the terminal to the real CLI (back here when it exits). /runtime sessions lists runtime sessions to pick up. /runtime stop <session> stops a running one. List the ready ones with gizzi agents harness runtimes, and everything with --all (gizzi runtime catalog --all for the full registry).', {
      display: 'system',
    })
    return
  }
  const [verb, ...rest] = args.split(/\s+/)
  if (verb === 'sessions') return <RuntimeSessions onDone={onDone} />
  if (verb === 'open') {
    if (!rest[0]) {
      onDone('Usage: /runtime open <id>. Hands the terminal to the real CLI; it comes back when the CLI exits.', { display: 'system' })
      return
    }
    return <OpenRuntime runtimeId={rest[0]} onDone={onDone} />
  }
  if (verb === 'stop') {
    if (!rest[0]) {
      onDone('Usage: /runtime stop <session id> (see /runtime sessions).', { display: 'system' })
      return
    }
    const ok = await stopRuntimeSession(rest[0])
    onDone(ok ? 'Stopped. The session is idle and can be picked up again.' : 'Could not stop that session.', { display: 'system' })
    return
  }
  if (args) {
    const { closeRuntimeIds } = await botCli()
    const { getRuntime } = await import('@/runtime/providers/discovery/runtime-registry')
    const r = getRuntime(args)
    if (!r) {
      const close = closeRuntimeIds(args)
      onDone(`Unknown runtime '${args}'.${close.length ? ` Did you mean ${close.join(', ')}?` : ''} See gizzi runtime catalog --all.`, { display: 'system' })
      return
    }
    return <RuntimeCommand onDone={onDone} focusRuntime={r.id} />
  }
  return <RuntimeCommand onDone={onDone} />
}
