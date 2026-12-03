---
name: ui-copy
description: "Write interface text in plain words: button labels, empty states, error messages and onboarding, with 2 or 3 options each. Use when the user says write the copy for this screen, UI copy, microcopy, error message, empty state text, or what should this button say."
---

# UI copy

Write the words inside a product so a user knows what is happening and what to do next. Give a small set of real options, not one polished answer.

## Inputs

Required:
- The screen, state or moment (for example "empty projects list", "payment failed").
- What the user is trying to do and what the system actually did.

Helpful, ask once:
- Existing voice guide, glossary or earlier copy in the product (read it and match it).
- Character limits or the component (button, toast, modal, inline field).
- Languages needed, and any legal text that must stay as is.

If the repo or design file is connected, find nearby strings and the product's own terms before writing.

## Steps

1. **Collect the facts.** What happened, why, what the user can do, and what it costs them. If the cause is unknown, the copy must not claim one.
2. **Pick the job of the text.** Label an action, explain a state, recover from an error, or guide the first run.
3. **Write 2 or 3 options per item,** each different in approach (for example direct, friendlier, shortest). Do not give three near-copies.
4. **Apply the rules of the surface:**
   - Buttons: a verb plus the object ("Save changes", not "Submit"). Use the same word for the same action everywhere.
   - Empty states: say what belongs here, why it is empty, and the one action to fill it.
   - Errors: what went wrong, what to do next, in that order. No blame, no codes alone, no "Oops".
   - Onboarding: one idea per step, a visible way to skip, and the reward stated as what the user can now do.
   - Confirmations for destructive actions: name the thing and the result ("Delete 3 files. This cannot be undone").
5. **Check each option:** reads aloud in under two seconds where possible, sentence case, plain words, no jargon the user has not met, fits the limit.
6. **Recommend one** per item and give the reason in a few words.

## Output format

```
# UI copy: [screen or flow]
Based on: [existing strings read, voice guide, or none]
## Items (table: element / state / option A / option B / option C / recommended)
## Terms used (word / meaning / keep consistent in)
## Needs a decision (facts missing, legal review, translation notes)
```

## Worked example (fictional: Northwind Bakery ordering app)

```
| element | state | option A | option B | option C | recommended |
| Error banner | Pickup slot full | That slot is full. Pick another time. | Sorry, no spots left at 9:00. Try 9:30 or later. | Slot unavailable. | B: says why and what to do next |
| Button | Reorder | Reorder | Order again | Repeat last order | C: matches the order history label |
## Terms used
| word | meaning | keep consistent in |
| Pickup slot | 30-minute collection window | cart, confirmation, emails |
## Needs a decision
Allergen wording needs the bakery owner's approval before it ships.
```

## Rules

- Do not promise outcomes the product cannot guarantee (no "instantly", "never fails", "guaranteed").
- Keep the brand voice already in the product. If there is none, use plain, direct sentence-case text with no hype.
- Do not invent product facts, limits or prices. Use a placeholder in brackets and list it under "needs a decision".
- Avoid "--", all caps for emphasis, and exclamation marks unless the product already uses them.
- Legal, billing and security text is a draft for the user and their reviewer to approve.
- Do not change strings in code or a design tool unless the user says so.
