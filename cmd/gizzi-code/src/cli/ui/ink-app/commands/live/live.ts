import type { LocalCommandCall } from '../../types/command.js'
import { liveErrorText, runLiveCommand } from './live-run.js'

/** /live [stop [agent] | approve <id> | deny <id> | here]: Allternit Live status and controls. */
export const call: LocalCommandCall = async (args) => {
  try {
    const value = await runLiveCommand(args.trim().split(/\s+/).filter(Boolean))
    return { type: 'text', value }
  } catch (e) {
    return { type: 'text', value: liveErrorText(e) }
  }
}
