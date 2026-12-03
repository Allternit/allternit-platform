---
name: feature-spec
description: "Write a feature spec or PRD: problem, goals, non-goals, user stories, requirements, success metrics and open questions. Use when the user says write a spec, write a PRD, spec this feature, define requirements, or scope this idea."
---

# Feature spec

Turn a problem or feature idea into a spec an engineer, designer and stakeholder can each read and act on. The spec states what is known, what is assumed, and what is still open.

## Inputs

Required:
- The problem or feature idea, in the user's words.
- Who it is for (user type or segment).

Helpful, ask once and move on if they have none:
- Evidence: research notes, support tickets, metrics, customer requests.
- Constraints: deadline, team size, technical limits, legal or compliance needs.
- Related specs, roadmap items or earlier decisions.

Check connected apps first (docs, tracker, chat, analytics) for related material before asking.

## Steps

1. **Restate the problem.** One paragraph: who has the problem, what they do today, what it costs them. Separate evidence from assumption.
2. **Set goals and non-goals.** 2 to 4 goals that are outcomes, not features. Non-goals name things a reader might expect and that are out of scope, each with a reason.
3. **Write user stories.** "As a [user], I want [capability], so that [benefit]." Keep each to one capability. Group by user type.
4. **List requirements.** Mark each Must, Should or Could (MoSCoW). Every Must gets acceptance criteria written as checkable statements (given, when, then).
5. **Define success metrics.** One leading indicator (changes in days or weeks) and one lagging indicator (changes in months). Give the baseline if known and a target only if the user supplies one. Say how each is measured.
6. **List open questions.** For each: the question, who can answer it, and what it blocks. Do not guess an answer to fill a gap.
7. **Note timeline and dependencies.** Only what the user gave you or what the requirements imply. Do not invent dates.
8. **Check scope.** Flag any requirement that does not trace to a goal. Offer to move it to non-goals or a later phase.

## Output format

```
# [Feature name]: spec
Status: draft | Owner: [name] | Date: [date]
## Problem
## Goals / Non-goals
## Users and user stories
## Requirements (table: ID / requirement / priority / acceptance criteria)
## Success metrics (table: metric / baseline / target / how measured)
## Open questions (table: question / owner / blocks)
## Dependencies and timeline
## Assumptions (things treated as true but not confirmed)
```

## Rules

- Never invent user quotes, metrics, baselines or targets. If a number is missing, write "unknown" and list it under open questions.
- Open questions stay open. Do not resolve them by guessing.
- Do not post the spec to a tracker or doc tool, and do not send it to anyone. It is a draft for the user.
- Keep requirements testable. Replace words like "fast" or "easy" with a measurable statement or an open question.
- Keep it as short as the feature allows. A small feature needs one page.
