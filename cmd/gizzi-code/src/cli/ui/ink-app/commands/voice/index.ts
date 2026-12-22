import type { Command } from '../../commands'

const voice = {
  type: 'local',
  name: 'voice',
  aliases: ['dictation'],
  description: 'Dictation (on/off) and local spoken replies (tts/text)',
  supportsNonInteractive: true,
  load: () => import('./voice.js'),
} satisfies Command

export default voice
