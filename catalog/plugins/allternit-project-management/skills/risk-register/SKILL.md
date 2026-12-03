---
name: risk-register
description: "Build or update a project risk register: each risk with likelihood, impact, owner, mitigation and a trigger. Use when the user says what could go wrong, risk register, risk review, identify risks, or wants to check risks before a milestone or kick-off."
---

# Risk register

Produce a short register the team will actually keep up. A risk is an event that may happen and would hurt the project. Something already happening is an issue; list it separately.

## Inputs

Required:
- The project: a charter, a plan, or a description of what is being delivered.

Helpful, ask once:
- An existing register or risk list to update.
- Past problems on similar projects.
- Who owns which area of the work.

If a tracker or document store is connected, read the current register, open issues, blocked items and recent status notes first. Cite item ids. Do not duplicate a risk that is already recorded; update it.

## Steps

1. **Collect candidates.** Go through the scope area by area: people and availability, suppliers and approvals, requirements that are still moving, technology or tools, money, dates tied to outside events, regulation, and the sponsor's attention. Add risks the user raised.
2. **Write each risk as a cause and an effect.** "Because the vendor has not confirmed the delivery slot, the install may slip." Not "vendor risk".
3. **Rate likelihood.** Low, medium or high, with a one-line reason. If you have no evidence, write "unknown" rather than picking medium.
4. **Rate impact.** Low, medium or high, and say what is hit: time, cost, quality, safety, reputation. Give a range in days or money only when the user supplied the basis.
5. **Score and sort.** Use likelihood times impact on a 1 to 3 scale each (1 to 9). Sort by score. Keep unknown-rated risks in their own block at the top for follow-up.
6. **Assign an owner.** A named person the user gave, or "unassigned". Do not volunteer people.
7. **Plan the response.** Pick one: avoid, reduce, transfer, or accept. State the specific action, not "monitor". For accepted risks, say why.
8. **Set a trigger.** The observable sign that the risk is becoming real ("approval not received by the start of week 3"). Triggers tell the owner when to act.
9. **Separate issues.** Anything that has already happened goes in an issues list with an owner and a next step.

## Output format

```
# Risk register: [Project]
Date, source of this version, rated by
## Top risks (3 to 5, one line each)
## Register (table: id, risk (cause and effect), likelihood, impact, score, owner, response, mitigation action, trigger, status)
## Needs a rating (risks with unknown likelihood or impact, and who could rate them)
## Issues already happening (table: issue, owner, next step)
## Changes since last version (new, changed, closed)
```

## Quality checks

- Each risk has an owner or is clearly flagged "unassigned".
- Each mitigation is an action someone could start this week.
- Each risk has a trigger a person could observe.
- The register has fewer than about 15 active risks. Merge or drop the rest and say so.

## Rules

- Do not invent probabilities as percentages or costs. Use the three-level scale and mark unknowns.
- Do not present the register as complete. State what areas were not reviewed.
- Regulated or safety risks: say the register is a draft for the responsible person to review.
- Do not send the register or write it to a tracker until the user says to.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
