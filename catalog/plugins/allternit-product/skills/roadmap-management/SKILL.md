---
name: roadmap-management
description: "Build or update a product roadmap and prioritize work with RICE, ICE, MoSCoW or value-vs-effort. Use when the user says build a roadmap, reprioritize, what should we build next, map dependencies, or plan capacity."
---

# Roadmap management

Create or update a roadmap the user can defend. The framework is a means; the reasoning behind each ordering is the product.

## Inputs

Required:
- The items to place: features, projects or bets, with a line on each.
- The planning horizon (this quarter, next two quarters, a year).

Helpful, ask once and move on if they have none:
- Goals or OKRs the roadmap should serve.
- Team capacity (people, weeks, known time off or other commitments).
- Existing roadmap, to update rather than rebuild.
- Known dependencies and fixed dates.

Check connected apps (tracker, docs, chat) for the current roadmap and item status before asking.

## Steps

1. **Pick the format.** Now / Next / Later for uncertain horizons, quarterly themes for stable planning, OKR-aligned for goal-driven teams. Use the user's existing format if there is one.
2. **Score the items.** RICE (reach, impact, confidence, effort) when there is data, ICE for quick passes, MoSCoW for fixed-scope releases. Show the inputs for every score, and mark estimates as estimates. Do not invent reach or impact numbers; ask or mark unknown.
3. **Map dependencies.** List what blocks what, across teams and systems. Flag any chain with a single owner or an external party.
4. **Check capacity.** Compare total effort with stated capacity. If it does not fit, say by how much and name what would move out. Keep a buffer for unplanned work and say what size you used.
5. **Order and justify.** For each placed item, one line on why it sits there. Note ties and judgment calls.
6. **Describe changes.** When updating, list what moved, what was added, what was cut, and why. Name who may be affected.
7. **List risks.** Dependencies, low-confidence items, capacity gaps.

## Output format

```
# Roadmap: [horizon]
Status overview (what changed since last version)
## Roadmap (Now / Next / Later or by quarter, each item: name, goal served, owner, status, confidence)
## Prioritization (table: item / framework inputs / score / note)
## Dependencies
## Capacity check (needed vs available)
## Risks and open questions
## Changes this update (moved / added / cut / reason)
```

## Rules

- Never invent scores, dates, capacity or status. Mark anything unconfirmed.
- A score does not decide by itself. Say where you would override it and why.
- Do not edit the tracker or send the roadmap anywhere. It is a draft for the user to review and share.
- Do not present dates as commitments unless the user says they are.
- When the roadmap changes, offer a stakeholder update through the stakeholder-comms skill.
