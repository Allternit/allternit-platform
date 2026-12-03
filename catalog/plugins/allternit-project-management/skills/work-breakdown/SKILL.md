---
name: work-breakdown
description: "Break a project or deliverable into a work breakdown structure: tasks with owners, estimates as ranges and dependencies, as a table plus a Mermaid gantt. Use when the user says break this down, make a WBS, plan the tasks, estimate this project, or what needs to happen and in what order."
---

# Work breakdown

Turn a scope into tasks small enough to own and estimate. Output a table and a Mermaid gantt the user can paste into a document. Works for any project, software or not.

## Inputs

Required:
- The scope: a charter, a brief, a goal, or a list of deliverables.
- A start point, or "unknown". Do not assume today is the start.

Helpful, ask once:
- Who is available and how much time they have each week.
- Hard dates (an event, a contract end, a regulatory deadline).
- Tasks already done or already in a tracker.

If Linear, Jira, GitHub, Asana, or a similar tracker is connected, read the existing items first. Reuse them, cite their ids, and mark which tasks are new.

## Steps

1. **Decompose by deliverable.** Start from what must exist at the end, then list the work to produce each one. Three levels at most: deliverable, work package, task.
2. **Size the tasks.** A task is something one person can finish in about one to five working days. Split anything larger. Merge anything under half a day into a neighbour.
3. **Assign owners.** Use only names or roles the user gave. Otherwise write "unassigned". Do not spread names across tasks to look complete.
4. **Estimate as ranges.** Give low and high in working days for each task, plus the assumption behind the range ("copy supplied by client", "no legal review needed"). A task with no basis for an estimate gets "needs estimate" and a note on who could size it. Never give a single number, and never call a range a commitment.
5. **Record dependencies.** For each task, list the task ids that must finish first. Check there are no loops. Mark tasks waiting on someone outside the team.
6. **Find the critical path.** Add the low and high durations along the longest dependency chain. Report it as a range, for example "9 to 15 working days from start, if the assumptions hold".
7. **Draw the gantt.** Use the low-end estimate for the bar and note that the high end moves later bars. Use relative days if there is no start date.
8. **Flag gaps.** Tasks with no owner, no estimate, or an outside dependency. List them separately.

## Output format

```
# Work breakdown: [Project]
Scope source, start (or unknown), date prepared
## Tasks (table: id, task, owner, low days, high days, depends on, assumption)
## Critical path (ids, total range, what would change it)
## Gantt (Mermaid)
## Gaps (unassigned, unestimated, external dependencies)
```

Mermaid shape:

```
gantt
  title [Project] (low-end estimate)
  dateFormat YYYY-MM-DD
  section Deliverable A
  T1 Task name :t1, 2026-01-05, 3d
  T2 Task name :t2, after t1, 4d
```

If the start is unknown, use a placeholder date and say so in the caption.

## Quality checks

- Every deliverable in scope has at least one task. Every task traces to a deliverable.
- No task has an owner the user did not name.
- Ranges are present on every estimated task, and the high end is not more than three times the low end without a stated reason.
- The gantt matches the table: same ids, same dependencies.

## Rules

- Do not invent progress, owners, or numbers. Mark unknowns.
- Estimates are ranges with stated assumptions, never promised dates.
- Do not create tickets or update a tracker unless the user says to. Offer a list they can approve first.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
