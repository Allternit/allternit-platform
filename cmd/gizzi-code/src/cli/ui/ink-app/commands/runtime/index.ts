import type { Command } from '../../commands.js'

/**
 * `/runtime` (Harness & Bots 2.0, plan D7): pick the runtime (how it works)
 * and the brain (how it thinks) for this session, or for the bot in a /bots
 * chat. `/model` stays the quick brain-only switch.
 * `/runtime open <id>` hands the terminal to the real CLI in the card's
 * session; `/runtime sessions` lists the runtime session cards to pick up;
 * `/runtime card <session id>` prints one (the id in allternit://runtime-card/<id>).
 */
export default {
  type: 'local-jsx',
  name: 'runtime',
  description: 'Choose the runtime (how it works) and brain (how it thinks)',
  argumentHint: '[runtime | open <id> | sessions | card <session> | bots | respond <session> | connect <vendor> | stop <session>]',
  load: () => import('./runtime.js'),
} satisfies Command
