/** Plain words for when a routine runs. Event routines never read as "once" or manual. */
export function eventWords(event: string): string {
  switch (event) {
    case "pull_request.merged":
      return "when a pull request merges"
    case "pull_request.opened":
      return "when a pull request opens"
    case "booking.created":
      return "when a booking comes in"
    default:
      return `when ${event.replace(/[._]/g, " ")} happens`
  }
}

/** Schedule text for a list row. Local cron jobs never carry an event, but guard in case one does. */
export function scheduleWords(schedule: unknown, describeCron: (s: never) => string): string {
  const s = schedule as { type?: string; event?: string } | null
  if (s && s.type === "event" && s.event) return eventWords(s.event)
  return describeCron(schedule as never)
}

/** Template routine note: event routines run in the app, not in local Gizzi cron. */
export function templateRoutineWords(r: { cron: string | null; event: string | null; scheduleLabel: string | null }): string {
  if (r.event) return `runs in the Allternit app ${eventWords(r.event)} (needs a GitHub webhook there)`
  return r.scheduleLabel ?? ""
}
