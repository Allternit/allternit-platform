---
name: retrospective
description: "Run a retrospective from notes or tracker data: what worked, what did not, causes, and actions with owners and check dates. Use when the user says retro, retrospective, lessons learned, post-project review, what went well, or pastes notes from a team review."
---

# Retrospective

Turn raw notes, survey answers or a tracker history into a short record of what the team learned and what it will change. Blame stays out; patterns and causes go in. This works for a sprint, a milestone, a finished project, or an event.

## Inputs

Required:
- The period or project being reviewed.
- Raw material: meeting notes, written comments from the team, a timeline, or the user's own account.

Helpful, ask once:
- The goals and plan, so results can be compared with intent.
- Actions from the last retro and whether they were done.
- Who attended, so owners come from the room.

If a tracker is connected (Linear, Jira, GitHub, Asana), read the period's items: what slipped, what was reopened, what was blocked longest. Cite item ids as evidence. Do not draw conclusions from the data that the user has not seen.

## Facilitating a live retro

If the user wants to run the session rather than analyse notes, give them a plan: five minutes to restate the goal, ten for each person to write what worked and what did not, ten to group the notes into themes, ten to choose the top two or three themes to act on, five to agree actions. Then wait for their notes and continue with the steps below.

## Steps

1. **Review last actions.** For each action from the previous retro: done, partly done, not done, with a reason. Unfinished actions are the first thing to discuss.
2. **Build a short timeline.** Key events in order, from the notes or tracker. Mark where plan and reality diverged.
3. **Sort comments.** What worked, what did not, and what was confusing. Quote the team's words where you can. Count how many people raised a point when the notes show it.
4. **Find the causes.** For each of the top two or three problems, ask why until the answer is something the team could change. Separate causes inside the team's control from those outside. For outside causes, name who could be told.
5. **Keep what worked.** List practices to continue, so they are not lost in the focus on problems.
6. **Write actions.** Each action is a change someone can start: what, owner, and check date. Limit to three. Each has a way to tell it worked ("approval turnaround under two days on the next two milestones"). If no owner is named, write "unassigned" and ask.
7. **Note unresolved questions.** Things the team could not agree on or did not have evidence for.

## Output format

```
# Retrospective: [Project or period]
Date, attendees, source of notes
## Last actions (table: action, owner, status, note)
## Timeline (short)
## What worked
## What did not (with evidence or item ids)
## Causes (table: problem, cause, in our control?, who to tell)
## Actions (table: action, owner, check date, how we will know)
## Open questions
```

## Quality checks

- No named individual is blamed. Describe process and conditions.
- Every action has an owner or is flagged "unassigned", and a check date.
- Every problem links to evidence: a quote, a count, or an item id.
- At most three new actions. A longer list is not acted on.

## Rules

- Never invent comments, quotes, owners, or numbers. Mark unknowns.
- Do not post actions to a tracker, message the team, or schedule the next retro unless the user says to.
- Personal or sensitive remarks in the notes stay out of the written record unless the person agreed. Ask when unsure.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
