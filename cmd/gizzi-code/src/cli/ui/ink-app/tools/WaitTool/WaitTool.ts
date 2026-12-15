import { z } from 'zod/v4'
import { jobWatch } from './jobs.js'
import { AsyncToolsRules } from '@/shared/async-tools/rules'
import { buildTool, type ToolDef } from '../../Tool.js'


const schema = z.object({ timeout_seconds: z.number().int().positive().optional() })
const description = 'Wait for a running background job when no other work remains. Call alone. Job notifications carry the results.'

export const WaitTool = buildTool({
  name: 'wait',
  userFacingName: () => 'Wait for jobs',
  searchHint: 'wait for background jobs',
  maxResultSizeChars: 2000,
  inputSchema: schema,
  isReadOnly: () => true,
  isConcurrencySafe: () => true,
  toAutoClassifierInput: () => '',
  async description() { return description },
  async prompt() { return description },
  renderToolUseMessage: () => 'background jobs',
  mapToolResultToToolResultBlockParam(output, id) {
    return { type: 'tool_result', tool_use_id: id, content: output }
  },
  async call({ timeout_seconds }, context) {
    const { getAppState, responseToolCount } = context
    const start = Date.now()
    const until = start + Math.min(timeout_seconds ?? 600, 600) * 1000
    const { running, ready, steer, wait } = jobWatch(context)
    const initial = running()
    if (responseToolCount === 1) await wait(until)
    const settled = () => initial.some(t => getAppState().tasks[t.id]?.status !== 'running')
    return { data: AsyncToolsRules.chooseWaitAnswer({
      callStaysRunning: running().length > 0,
      messageHasLateResult: ready() || settled(),
      userMessageInterrupted: steer(),
      heldSeconds: Math.floor((Date.now() - start) / 1000),
    }) }
  },
} satisfies ToolDef<typeof schema, string>)
