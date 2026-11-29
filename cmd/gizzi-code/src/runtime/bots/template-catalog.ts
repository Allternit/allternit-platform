/**
 * Allternit bot templates for the /bots pane ("new from template").
 *
 * The catalog JSON is generated from allternit-ai by
 * surfaces/allternit-mobile/ios/Scripts/meet-bot-catalog/gen.mjs; don't hand-edit it.
 * Routines are NOT installed here: the cron job store has no disabled state, and
 * routines are installed OFF by default everywhere in Allternit, so we only describe them.
 */
import catalog from "./catalog/allternit-templates.json"
import type { CreateBotInput } from "@/runtime/bots/bot-store"
import { templateRoutineWords } from "@/runtime/bots/routine-words"

export interface TemplateRoutine {
  id: string
  label: string
  title?: string
  cron: string | null
  event: string | null
  prompt: string
  scheduleLabel: string | null
}
export interface BotTemplate {
  id: string
  name: string
  tagline: string
  description: string
  instructions: string
  routines: TemplateRoutine[]
}
export interface TeamTemplate {
  id: string
  title: string
  tagline: string
  bots: string[]
  plan: string[]
}

export function botTemplates(): BotTemplate[] {
  return (catalog as { bots: BotTemplate[] }).bots
}
export function teamTemplates(): TeamTemplate[] {
  return (catalog as { teams: TeamTemplate[] }).teams
}

/** Map a template to createBot input: slug name = template id, title = display name, SOUL = instructions. */
export function templateToCreateBotInput(t: BotTemplate): CreateBotInput {
  return {
    name: t.id,
    title: t.name,
    description: t.description || t.tagline,
    ...(t.instructions.trim() ? { soul: t.instructions } : {}),
  }
}

/** Plain-words note about the routines we did not install. Empty when there are none. */
export function routinesNote(t: BotTemplate): string {
  if (t.routines.length === 0) return ""
  const words = t.routines
    .map((r) => `${r.title || r.label}${templateRoutineWords(r) ? ` (${templateRoutineWords(r)})` : ""}`)
    .join("; ")
  return `Routines: ${words}. Not installed yet — turn them on in the app, or add one with: gizzi agents bot routine add ${t.id} --schedule <cron> --prompt <text>`
}

/** Lines printed when a team is chosen. Teams only run in the Allternit app. */
export function teamSummaryLines(team: TeamTemplate, bots: BotTemplate[] = botTemplates()): string[] {
  const nameOf = (id: string) => bots.find((b) => b.id === id)?.name ?? id
  return [
    `${team.title} — ${team.tagline}`,
    `Bots: ${team.bots.map(nameOf).join(", ")}`,
    ...team.plan.map((s, i) => `${i + 1}. ${s}`),
    "Start teams in the Allternit app",
  ]
}
