---
name: user-flow
description: "Map a user flow step by step with the empty, loading, error and success states, as a Mermaid diagram plus a table. Use when the user says map the flow, user flow, sign-up flow, what happens when, flow diagram, or wants every state of a feature listed."
---

# User flow

Turn a feature or task into a flow a team can review: each step, what the user sees, what can go wrong, and where it ends.

## Inputs

Required:
- The task or feature (for example "invite a teammate", "pay an invoice").
- Where the flow starts and what counts as done.

Helpful, ask once:
- Who the user is and which platform.
- Existing screens, specs or code to read. Read them first; map what exists, then mark proposed steps as proposed.
- Rules that change the path: permissions, plans, feature flags, required data.

If a design file or repo is connected, read the real screens and routes before asking.

## Steps

1. **State the entry points.** Where can the user begin (menu, link, email, deep link)? List each.
2. **Write the happy path** as numbered steps, one user action each, with the screen or surface.
3. **For every step, define the states:**
   - Empty: nothing to show yet; what invites the next action.
   - Loading: what is shown, and what if it is slow or times out.
   - Error: what can fail (validation, network, permission, conflict) and what the user can do next.
   - Success: what confirms it and where the user goes next.
4. **Add branches.** Cancel and back, skip, already done, signed out, no permission, offline, repeated attempt.
5. **Mark the exits.** Every path should end at a named place: done, abandoned, or handed to support.
6. **Flag gaps.** A step with no error state, a dead end, a screen you could not confirm exists, an unclear owner.
7. **Draw it** in Mermaid, keeping it small enough to read. Split into sub-flows if it passes about 15 nodes.

## Output format

````
# User flow: [name]
Basis: [existing screens read, or proposed from the description]
## Diagram
```mermaid
flowchart TD
  A[Entry] --> B[Step]
  B -->|error| C[Error state]
```
## Steps and states (table: # / step / user sees / empty / loading / error / success / next)
## Branches and exits
## Gaps and open questions
````

## Worked example (fictional: Northwind Bakery ordering app)

```
## Diagram
flowchart TD
  A[Home] -->|Reorder| B[Cart pre-filled]
  B -->|item sold out| C[Swap or remove item]
  C --> B
  B -->|Pay| D[Confirmation]
## Steps and states (excerpt)
| # | step | user sees | empty | loading | error | success | next | basis |
| 1 | Home | "Reorder Saturday box" button | No past orders: button hidden | Skeleton card | Order history failed: show "Browse menu" | Button | 2 | exists |
| 2 | Cart pre-filled | 4 items, total, pickup slot | n/a | Spinner on total | "Sourdough is sold out. Swap or remove." | Pay button on | 3 | proposed |
```

## Rules

- Mark each step as "exists" (seen in the product or code) or "proposed". Do not present a guess as the current behavior.
- Use the product's own names for screens and buttons.
- Do not invent metrics such as drop-off rates. Suggest which step to measure instead.
- Keep the user's existing patterns and design system when proposing new steps.
- Do not push the diagram or table to a design tool, wiki or repo unless the user says so.
