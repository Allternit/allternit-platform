import type { Command } from '../../commands.js'

/**
 * /delivery today | load [truck] | week | add <photo path> | texts — the
 * Delivery crew tools (cloud MCP `/mcp/delivery`) as compact tables. Texts
 * waiting for approval show as a card with the exact text and the recipient's
 * full number and hash. Standalone OAuth hands approval off to the first-party
 * Delivery screen because it has no host-held Clerk session proof. The model cannot approve.
 */
const delivery = {
  type: 'local-jsx',
  name: 'delivery',
  description: 'Delivery crew: service_summary <order>, links <order>, app [order], today, load [truck], week, add <photo>, texts, open <crew-link>, login, workspace <id>',
  argumentHint: 'service_summary <order> | links <order> | app [order] | today | load [truck] | week | add <photo path> | texts | open <crew-link> | login | workspace <id>',
  load: () => import('./delivery.js'),
} satisfies Command

export default delivery
