import { expect, test } from 'bun:test'
import type { ToolUseContext } from '../../src/cli/ui/ink-app/Tool'
import { jobWatch, rememberAutoJob } from '../../src/cli/ui/ink-app/tools/WaitTool/jobs'

test('only automatic detachments hold the main turn and abort releases the hold', async () => {
  const ids = new Set<string>()
  rememberAutoJob(ids, { backgroundTaskId: 'server' })
  rememberAutoJob(ids, { backgroundTaskId: 'build', assistantAutoBackgrounded: true })
  const task = { type: 'local_bash', status: 'running', isBackgrounded: true }
  const tasks = {
    server: { ...task, id: 'server' },
    build: { ...task, id: 'build' },
    child: { ...task, id: 'child', agentId: 'another-agent' },
  }
  const abortController = new AbortController()
  const ctx = { abortController, getAppState: () => ({ tasks }) } as unknown as ToolUseContext
  expect(jobWatch(ctx).running().map(t => t.id)).toEqual(['server', 'build'])
  const watch = jobWatch(ctx, ids)
  expect(watch.running().map(t => t.id)).toEqual(['build'])
  const held = watch.wait(Infinity)
  abortController.abort()
  expect(await held).toBe(false)
})
