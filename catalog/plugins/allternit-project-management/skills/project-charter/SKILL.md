---
name: project-charter
description: "Write a project charter: purpose, scope, goals, non-goals, stakeholders, constraints, assumptions and success measures. Use when the user says start a project, write a charter, define scope, kick-off document, or asks what a project is and is not meant to do."
---

# Project charter

Produce a one to two page charter the sponsor and team can agree to before work starts. It works for any project: a product launch, an event, a migration, a research study, an office move. It uses what the user tells you, any pasted brief or notes, and connected apps (documents, email, chat, trackers) when they exist.

## Inputs

Required:
- What the project is for, in the user's words.
- Who asked for it (the sponsor) and who will do the work.

Helpful, ask once and move on if the user has none:
- A target window (a month, a quarter), a budget, or a hard external date.
- Existing documents: a brief, a request email, an earlier plan.
- People affected by the result who are not on the team.

If a tracker such as Linear, Jira, GitHub, or Asana is connected and the project already has items, read them first and cite item ids. Do not recreate work that is already tracked.

## Steps

1. **State the purpose.** One or two sentences: the problem or opportunity, and who it matters to. If the user gave only a solution ("build a portal"), ask what it is meant to change.
2. **List goals.** Three to five outcomes, each stated so a person could later say whether it happened.
3. **List non-goals.** Things a reasonable person might assume are included but are not. Ask the user for at least two. Non-goals prevent most scope arguments.
4. **Define scope.** In scope, out of scope, and "not decided yet". Keep undecided items visible rather than guessing.
5. **Name stakeholders.** Sponsor, owner, team, people consulted, people who only need to be told. Use names the user gave. If a role has no name, write "unassigned".
6. **Record constraints and assumptions.** Constraints are fixed (date, budget, regulation, tools). Assumptions are things you are treating as true that could be wrong. Each assumption gets a way to check it.
7. **Set success measures.** For each goal, one measure, its current value if known, and the target. If the baseline is unknown, write "baseline unknown" and add a step to find it.
8. **List known risks and open questions.** A short list. Point to the risk-register skill for the full version.
9. **Add sign-off.** Names and a blank date. Do not mark anyone as having approved.

## Output format

```
# Charter: [Project name]
Sponsor, owner, version date, status (draft)
## Purpose
## Goals
## Non-goals
## Scope (in / out / not decided)
## Stakeholders (table: name or role, involvement, what they need)
## Constraints and assumptions (table: item, type, how to check)
## Success measures (table: goal, measure, baseline, target, source)
## Known risks and open questions
## Sign-off (table: name, role, date blank)
```

## Quality checks

- Every goal has a measure. Every measure has a source someone can look at.
- Non-goals are specific, not "anything else".
- No dates stated as promises. A target window is written as a window with its assumptions.
- The charter fits two pages. Cut background before cutting non-goals.

## Rules

- Never invent owners, budgets, dates, baselines, or approvals. Mark unknowns "unknown" and list who could supply them.
- If the request implies regulated work (legal, finance, health, hiring), say the charter does not replace review by the responsible person.
- Do not post the charter to a tracker, share it, or send it for sign-off until the user says to.
- After the charter is agreed, offer /wbs to break the scope into tasks and /raci to settle responsibilities.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
