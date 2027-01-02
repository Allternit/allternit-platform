import type { Command } from '../../commands'
import { consoleEnabled } from '@/cli/work/console'

/** Work views from Desktop, in the terminal: decisions, PR checks, projects, routines. */
export const decisions = {
  type: 'local-jsx',
  name: 'decisions',
  description: 'Everything agents are waiting on, across all sessions and bots: answer questions, allow or deny (1-9 answer · y/a/n)',
  load: () => import('./decisions.js'),
} satisfies Command

export const pr = {
  type: 'local-jsx',
  name: 'pr',
  description: "This branch's pull request and its live checks (enter opens a check, o opens the PR)",
  load: () => import('./pr.js'),
} satisfies Command

export const projects = {
  type: 'local-jsx',
  name: 'projects',
  description: 'Your projects, status and text pad; sessions PROJECT | attach PROJECT SESSION EXPECTED_PROJECT_OR_null | detach PROJECT SESSION | approve PROJECT THREAD',
  load: () => import('./projects.js'),
} satisfies Command

export const routines = {
  type: 'local-jsx',
  name: 'routines',
  aliases: ['routine'],
  // Hidden alias of /loops (overhaul plan D4): still opens the routines view.
  isHidden: true,
  description: 'Your routines with next and last runs (p pauses or resumes)',
  load: () => import('./routines.js'),
} satisfies Command

export const computers = {
  type: 'local-jsx',
  name: 'computers',
  description: 'Your computers grouped, with status and meters; open one for its snapshot, services and ports (read-only)',
  isEnabled: () => consoleEnabled(),
  load: () => import('./computers.js'),
} satisfies Command

/** The Sleep tab of the work views. Reached from the work views, not listed as its own slash command (D11). */
export const sleep = {
  type: 'local-jsx',
  name: 'sleep',
  description: 'Allternit Sleep: last and next run, last report (n run now · p pause/resume)',
  isHidden: true,
  load: () => import('./sleep.js'),
} satisfies Command

/** Pods view (the Office floor's grouping). Hidden: reached from the team/factory entry, not a new top-level command (D11). */
export const pods = {
  type: 'local-jsx',
  name: 'pods',
  description: 'Your pods: Chief, one per active project, Team, with their bots and state',
  isHidden: true,
  load: () => import('./pods.js'),
} satisfies Command

export const company = {
  type: 'local-jsx',
  name: 'company',
  description: 'Your company from Office: your own and the built-in teams, their bots, and which are still to be made',
  load: () => import('./company.js'),
} satisfies Command

/** Connections as List, Grid or Deck over the live catalog. Hidden like Sleep (D11). */
export const connections = {
  type: 'local-jsx',
  name: 'connections',
  description: 'Connections as List, Grid or Deck with a capped More (tab mode · / filter · m more)',
  isHidden: true,
  load: () => import('./connections.js'),
} satisfies Command

export const accounts = {
  type: 'local-jsx',
  name: 'accounts',
  description: 'See plan usage and choose the account for this Allternit chat',
  argumentHint: '[session-id]',
  load: () => import('./accounts.js'),
} satisfies Command

export const spaces = {
  type: 'local-jsx', name: 'spaces',
  description: 'Beta workspaces: select a named Space; sessions and personal tools stay account-wide',
  load: () => import('./spaces.js'),
} satisfies Command
