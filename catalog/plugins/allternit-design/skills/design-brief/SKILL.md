---
name: design-brief
description: "Turn a rough request into a design brief: users, goal, constraints, success measure and references. Use when the user says write a design brief, scope this design, what are we designing, kick off a design project, or hands you a vague feature request that needs framing before design starts."
---

# Design brief

Produce a one-page brief a designer, or the user, can start from. It records what is known, marks what is a guess, and lists what is still open. It does not design the solution.

## Inputs

Required:
- The request in the user's words (a sentence is enough).
- Who it is for, if known.

Helpful. Ask once, in one short list, and move on if the user has none:
- The product or surface it lives in (web app, phone app, marketing page, internal tool).
- Deadline and who has to approve.
- Existing design system, brand guide or Figma file.
- Past research, support tickets, analytics or feedback the user already has.
- Technical limits (platform, framework, data that does not exist yet).

Check connected apps first: a docs or wiki app for earlier specs, a tracker for the ticket, a design tool for the current screens. Read what is there before asking.

## Steps

1. **Restate the request** in one or two sentences, in plain words. If it can be read two ways, name both and ask which.
2. **Name the users.** One primary user, up to two secondary. For each: who they are, what they are trying to get done, and where this request fits in their day. Use only what the user or the source material says. If you are guessing, label it "assumption".
3. **State the goal.** What should be true after this ships that is not true now? One sentence for the user's outcome, one for the business outcome.
4. **List constraints.** Platform, devices, existing components, brand, legal or policy text, accessibility level, dependencies on other teams, timeline.
5. **Define the success measure.** Pick one or two measures that could actually be observed (task completion, time on task, support contacts, conversion at a named step). Say where the number would come from. Do not invent a baseline or a target; if there is no baseline, write "baseline not measured" and suggest how to get one.
6. **Collect references.** Existing screens in the product, competitor or pattern examples the user supplied, and relevant guidelines. Link or name each one and say why it matters. Do not add references you have not seen.
7. **Write open questions** and the risks if they stay open. Order them by how much they would change the design.
8. **Scope.** What is in, what is out, and what is a later phase. Keep out-of-scope specific.

## Output format

```
# Design brief: [name]
Date, owner, status (draft)
## Request (user's words, then restated)
## Users (table: who / goal / context / source: stated or assumption)
## Goal (user outcome, business outcome)
## Constraints
## Success measure (measure / where it comes from / baseline)
## References (name or link / why it matters)
## Scope (in / out / later)
## Open questions (question / why it matters / who can answer)
## Suggested next step
```

## Worked example (fictional: Northwind Bakery ordering app)

```
# Design brief: Reorder last order
Date 2026-12-03, owner: Priya (product), status: draft
## Request
User's words: "Let regulars order the same thing again fast." Restated: a one-tap path from the home screen to a checkout pre-filled with the customer's last order.
## Users
| who | goal | context | source |
| Weekly regulars | Repeat the usual Saturday box | Phone, in a hurry | assumption |
| Office managers | Repeat a catering order | Desktop | stated |
## Goal
User: order in under 30 seconds. Business: more repeat orders.
## Success measure
| measure | where from | baseline |
| Time from open to paid | order logs | not known, needs pulling |
## Scope
In: reorder from home and order history. Out: editing saved orders. Later: subscriptions.
## Open questions
| question | why | who |
| What if an item is sold out? | Changes the checkout design | Kitchen lead |
```

## Rules

- Never invent user research, quotes, personas or metrics. If there is no research, say so and list the cheapest way to get some.
- Keep the user's existing design system and brand. Do not propose a restyle unless the request is a restyle.
- Say what you actually looked at (files, screens, tickets) and what you only had as a description.
- Keep it to one page. Cut filler before cutting open questions.
- Nothing is pushed to a design tool, tracker or repo unless the user says so. Offer it at the end.
