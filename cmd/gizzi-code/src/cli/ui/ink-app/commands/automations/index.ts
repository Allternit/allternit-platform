import type { Command } from '../../commands.js'

/**
 * /automations — your Automation Tasks with a live view of a run. A review is
 * read to its end before a key answers it, and the server takes the answer
 * from a proven person only; the model has no way to it.
 */
const automations = {
  type: 'local-jsx',
  name: 'automations',
  description: 'Your tasks: start, stop and follow them, and see what waits for your yes',
  load: () => import('./automations.js'),
} satisfies Command

export default automations
