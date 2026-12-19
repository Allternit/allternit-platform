import type { Command } from '../../commands'

// Allternit Live status and controls. The sessions list is /sessions.
const live = {
  type: 'local',
  name: 'live',
  description: 'Allternit Live: what is running, stop, approve, bring it here',
  argumentHint: '[stop [agent]|approve <id>|deny <id>|here]',
  supportsNonInteractive: true,
  load: () => import('./live.js'),
} satisfies Command
export default live
