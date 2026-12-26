import type { Command } from '../../commands.js'

export default {
  type: 'local',
  name: 'app',
  aliases: ['apps'],
  description: 'Inspect app setup, browse site capabilities, copy examples and check domains',
  argumentHint: 'setup <slug> | capabilities [id] [--copy] | domains <slug>',
  supportsNonInteractive: false,
  load: () => import('./app.js'),
} satisfies Command
