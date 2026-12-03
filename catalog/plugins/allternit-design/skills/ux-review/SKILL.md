---
name: ux-review
description: "Review a screen, screenshot, prototype or URL against usability heuristics and return findings ranked by severity with a fix for each. Use when the user says review this screen, UX review, what is wrong with this page, usability check, or shares a screenshot or link and asks for feedback."
---

# UX review

Give a heuristic review of one screen or a short flow. Each finding says what was seen, why it hurts the user, how severe it is, and what to change.

## Inputs

Required:
- The thing to review: a screenshot, a URL, a prototype link, a file in the repo, or a written description.
- The user's task on that screen (what are they trying to do?). If missing, infer the most likely task, say so, and ask the user to correct it.

Helpful, ask once:
- Who the users are and how experienced they are.
- Device: desktop, phone, both.
- Known complaints or numbers the user already has.

If you have a URL and can open pages, look at it at a desktop and a phone width. If you cannot open it, ask for screenshots. Do not review from the URL text alone.

## Steps

1. **Record what you saw.** Say in one line what you reviewed and how: screenshot, live page at two widths, code only, or description only. Everything below is limited to that.
2. **Walk the task** as the user would, step by step. Note where the next action is unclear, hidden or costs extra effort.
3. **Check against these heuristics:** visibility of status; match with the user's language; control and easy undo; consistency inside the product and with platform habits; error prevention; recognition over recall; efficiency for repeat use; focus and visual hierarchy; error messages that say what to do; help at the point of need.
4. **Check the states you can see.** Empty, loading, error, long text, many items. If a state was not shown, list it under "not seen" rather than assuming it is fine.
5. **Rank each finding.**
   - Blocker: the user cannot finish the task.
   - Major: the user finishes with real difficulty or likely errors.
   - Minor: friction or inconsistency.
   - Note: a polish item or a question.
6. **Write the fix** for each finding as a concrete change using the product's existing components and tokens where you can see them.
7. **Say what works.** Two or three things to keep, so they are not changed by accident.

## Output format

```
# UX review: [screen or flow]
Reviewed: [what, how, at what widths]  Task assumed: [task]
## Summary (3 sentences: biggest problem, overall read, what to fix first)
## Findings (table: # / severity / where / what I saw / why it matters / fix)
## What works
## Not seen (states, widths or flows I could not check)
## Questions for the team
```

## Worked example (fictional: Northwind Bakery ordering app)

```
Reviewed: screenshot of cart, phone width only  Task assumed: pay for a pickup order
## Findings
| # | severity | where | what I saw | why it matters | fix |
| 1 | Major | Cart footer | Pickup time is a grey label that looks fixed; tapping does nothing visible | The user cannot tell the slot can be changed | Style it as a field with a chevron and the label "Change" |
| 2 | Minor | Cart rows | "Remove" and "Edit" sit 8px apart | Likely mis-taps | Move "Remove" into a row menu |
## Not seen
Empty cart, sold-out item, desktop width.
```

Severity and heuristics detail is in [references/heuristics.md](references/heuristics.md).

## Rules

- Base every finding on something visible. Quote the label or point to the element. Do not report problems you only suspect; put those under questions.
- No made-up usage data, conversion numbers or "users will" claims. Say "likely" when it is a judgment.
- Keep the existing design system and brand. Propose fixes inside it; do not restyle by taste.
- Order findings by severity, not by position on the screen. Limit to the 10 that matter most unless asked for all.
- Accessibility detail goes to the accessibility-check skill; mention only obvious issues here.
- Do not change files, tickets or design tools unless the user says so.
