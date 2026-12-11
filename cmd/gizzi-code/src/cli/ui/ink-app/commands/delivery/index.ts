import type { Command } from '../../commands.js'

/**
 * /delivery today | load [truck] | week | add <photo path> | texts — the
 * Delivery crew tools (cloud MCP `/mcp/delivery`) as compact tables. Texts
 * waiting for approval show as a card with the exact text and the recipient's
 * last 4; y approves on this review surface (contract §11.4 lists `gizzi`),
 * n denies. The model cannot approve.
 */
const delivery = {
  type: 'local-jsx',
  name: 'delivery',
  description: 'Delivery crew: today, load [truck], week, add <photo>, texts',
  argumentHint: 'today | load [truck] | week | add <photo path> | texts',
  load: () => import('./delivery.js'),
} satisfies Command

export default delivery
