---
name: raci
description: "Build a RACI matrix from roles and deliverables, flagging gaps and overlaps in responsibility. Use when the user says who is responsible, RACI, who approves, clarify roles, ownership matrix, or when work is stalling because nobody owns it."
---

# RACI

Produce a responsibility matrix that shows, for each deliverable or decision, who does the work, who is accountable, who is consulted and who is informed. Then check it for the faults that cause confusion.

## Definitions

- **R (responsible):** does the work. More than one person can be R.
- **A (accountable):** answers for the result and approves it. Exactly one per row.
- **C (consulted):** gives input before the work is final. Two-way.
- **I (informed):** told after. One-way.

## Inputs

Required:
- The deliverables, tasks or decisions to cover (from a charter, a work breakdown, or the user).
- The people or roles involved.

Helpful, ask once:
- Who currently does what, in practice, if the user knows.
- Any rule that fixes an approver (a contract, a policy, a regulation).

If a tracker or org chart is connected, read it for assignees and reporting lines, and cite ids. Use names only from the user or those sources. If a role has no name, keep it as the role and write "unassigned".

## Steps

1. **List rows.** Deliverables and recurring decisions, not every task. Aim for 8 to 20 rows. If there are more, group them.
2. **List columns.** People or roles, with a short description under each name if the user supplied one. Keep to about 8 columns.
3. **Fill the matrix.** For each row put R, A, C or I in each column, leaving blank where a person has no part. Use the user's account of current practice; where you are proposing, mark the cell with an asterisk and say so.
4. **Run the checks.** For every row:
   - No A: gap. Nobody answers for it.
   - More than one A: overlap. Ask who actually decides.
   - No R: nobody does the work.
   - A and R on the same person for review-type rows: note the missing independent check if one is needed.
   - Too many C: slows decisions. Suggest trimming.
   - Many I and no C or R for a person: they may not need to be on the project.
   Then for each column: a person with R on many rows is a load risk; a person with no entries may be out of the project.
5. **Propose fixes.** For each fault, give one concrete option and mark it a proposal. Do not settle disputes yourself.
6. **List open questions.** Anything that needs a decision from the sponsor.

## Output format

```
# RACI: [Project]
Source of rows and roles, date, status (draft for agreement)
## Matrix (table: deliverable or decision, then one column per person or role)
## Gaps (rows with no A or no R)
## Overlaps (rows with more than one A, unclear ownership)
## Load (people with many R, people with none)
## Proposed fixes (each marked as a proposal)
## Questions for the sponsor
```

## Quality checks

- Every row has exactly one A, or appears in the gaps or overlaps list.
- Cells marked from assumption are asterisked and listed.
- The matrix fits on one screen. Group rows rather than shrink text.

## Rules

- Do not assign anyone a letter the user did not give or approve. Proposals are labelled as proposals.
- Do not tell anyone about their role, send the matrix, or write assignments to a tracker unless the user says to.
- Where the matrix covers legal, safety or financial sign-off, say the approver must be confirmed by the responsible person.
- After agreement, offer to copy the owners into the work breakdown.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
