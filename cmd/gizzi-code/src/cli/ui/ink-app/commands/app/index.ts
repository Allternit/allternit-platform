import type { Command } from '../../commands.js'

export default {
  type: 'local',
  name: 'app',
  aliases: ['apps'],
  description: 'Browse public site capabilities and copy SDK examples',
  argumentHint: 'capabilities [id] [--copy]',
  supportsNonInteractive: false,
  load: () => import('./app.js'),
} satisfies Command
