/**
 * PR report line for the /bots pane: "PRs: 4 opened, 3 merged, 1 closed".
 * Contract: GET /api/v1/bots/:bot_id/report-card?days=30 on allternit-api.
 * Only bots linked to an Allternit account bot (bot.json `platform.id`, set when
 * the bot's chat is first opened) have a server id; unlinked local bots are N/A
 * and show no line. 404 (older runtime), signed out or offline show nothing.
 */
import { platformRequest } from "@/runtime/bots/platform-api"

export interface ReportCard {
  prs?: { opened?: number; merged?: number; closed?: number }
}

export function formatReportLine(card: ReportCard | null | undefined): string {
  const p = card?.prs
  if (!p) return ""
  const opened = p.opened ?? 0
  const merged = p.merged ?? 0
  const closed = p.closed ?? 0
  if (opened + merged + closed === 0) return ""
  return `PRs: ${opened} opened, ${merged} merged, ${closed} closed`
}

export async function fetchReportLine(
  platformId: string | null | undefined,
  request: typeof platformRequest = platformRequest,
): Promise<string> {
  if (!platformId) return ""
  try {
    const card = await request<ReportCard>("GET", `/api/v1/bots/${encodeURIComponent(platformId)}/report-card?days=30`, undefined, { timeoutMs: 4000 })
    return formatReportLine(card)
  } catch {
    return ""
  }
}
