# Review heuristics and severity

Use with the ux-review skill. Each heuristic lists what to look for. These are working prompts, not a score sheet. A finding needs something you can point to on the screen.

## Heuristics

1. **Status is visible.** The user can tell where they are, what just happened and what is in progress. Look for: buttons that give no sign they were pressed, long waits with no progress, a save with no confirmation, no sign of the current step or tab.
2. **Words match the user's world.** Labels use terms the user would use, not internal names. Look for: jargon, database terms, abbreviations, status names that only staff know.
3. **The user stays in control.** There is a clear way out, back and undo. Look for: destructive actions with no confirm or undo, modals with no close, forced tours, steps that cannot be reversed.
4. **Consistency.** The same thing looks and works the same way across the product and with platform habits. Look for: two names for one action, buttons that change position or color between screens, non-standard icons.
5. **Errors are prevented.** The design makes the wrong action hard. Look for: free text where a picker fits, no limits or format hints, dangerous buttons next to common ones, missing defaults, submit allowed with missing data.
6. **Recognize, do not recall.** The options and the context are on the screen. Look for: codes to remember, hidden commands, a value needed on step 3 that was only shown on step 1, icon-only controls with no label.
7. **Repeat use is quick.** Frequent tasks take few steps. Look for: no saved values, no shortcuts or bulk actions, repeat tasks that need the whole flow again, no search or filter on long lists.
8. **Focus and hierarchy.** The eye goes to the main action first and the screen has one clear primary. Look for: several equal primary buttons, dense walls of text, decoration that outweighs the task, key info below the fold on a phone.
9. **Errors can be understood and fixed.** The message names the problem in plain words and says what to do. Look for: "Something went wrong", raw codes, errors far from the field, errors that clear the user's input.
10. **Help is where it is needed.** Short hints, examples and links at the point of confusion. Look for: a separate help center as the only help, empty states with no next step, first-run screens with no guidance.

## Also look at

- **States:** empty, loading, error, partial data, very long text, very many items, offline. Record any state you did not see as "not seen".
- **Phone:** reach of the primary action, tap targets, keyboard covering fields, content hidden by notches or bars.
- **Trust moments:** money, deletion, permissions, sharing. Is the consequence clear before the user commits?

## Severity

Rate the effect on the user's task, not how much effort the fix takes or how ugly it looks.

| Level | Meaning | Example |
| --- | --- | --- |
| Blocker | The user cannot complete the task, or loses data or money. | Pay button is hidden under the keyboard on a phone. |
| Major | The user completes the task with real difficulty, or many will likely make an error. | Required field is not marked until after submit. |
| Minor | Friction, inconsistency or delay that the user recovers from at once. | Two different words for "cart". |
| Note | Polish, a question, or a thing to keep an eye on. | Icon style differs slightly from the set. |

Rating tips:
- If two levels fit, take the lower one and say why in the finding. Do not inflate to get attention.
- A problem on a rare path rates lower than the same problem on the main path, but a Blocker on a rare path (account recovery, refund) is still a Blocker.
- Count a finding once. If the same label problem shows on four screens, list one finding and name the screens.
- Without usage data, do not state how many users are affected. Say "likely" and why.

## Writing the finding

One row: where it is, what you saw (quote the label), why it hurts the task, severity, and a fix using the product's own components. End the review with what works, so those parts are kept.
