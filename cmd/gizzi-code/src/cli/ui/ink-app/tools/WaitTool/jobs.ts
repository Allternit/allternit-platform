import { setTimeout as delay } from 'node:timers/promises'
import type { ToolUseContext } from '../../Tool.js'
import { getCommandQueue, isQueuedForAfterTurn } from '../../utils/messageQueueManager.js'

// Only automatic detachments belong to the current turn. Explicit background
// work (including servers) can outlive it. An explicit wait can observe both.
export function rememberAutoJob(ids: Set<string>, result: unknown) {
  if (!result || typeof result !== 'object') return
  const data = result as { assistantAutoBackgrounded?: boolean; backgroundTaskId?: string }
  if (data.assistantAutoBackgrounded && data.backgroundTaskId) ids.add(data.backgroundTaskId)
}

export function jobWatch(context: ToolUseContext, ids?: ReadonlySet<string>) {
  const { agentId, getAppState, abortController } = context
  const running = () => Object.values(getAppState().tasks).filter(task =>
    task.status === 'running' && (task.type === 'local_bash' || task.type === 'local_agent') &&
    task.isBackgrounded && task.id !== agentId &&
    (!ids || ids.has(task.id)) &&
    (task.type === 'local_bash' ? task.agentId === agentId : !agentId))
  const ready = () => getCommandQueue().some(cmd => cmd.mode === 'task-notification' &&
    cmd.agentId === agentId && typeof cmd.value === 'string')
  const steer = () => !agentId && getCommandQueue().some(cmd => cmd.mode === 'prompt' &&
    !cmd.origin && !cmd.isMeta && !cmd.agentId && !isQueuedForAfterTurn(cmd))
  async function wait(until: number) {
    const initial = running()
    while (!abortController.signal.aborted && Date.now() < until && !ready() && !steer() && initial.length && initial.every(task => getAppState().tasks[task.id]?.status === 'running')) {
      await delay(Math.min(250, until - Date.now()), undefined, { signal: abortController.signal })
        .catch(error => { if (!abortController.signal.aborted) throw error })
    }
    return !abortController.signal.aborted && ready()
  }
  return { running, ready, steer, wait }
}
